# -*- coding: utf-8 -*-
"""平台原生判题链路的单元测试（不连接 MySQL / Docker / Redis）。

覆盖：测试点快照映射、提交语言与用例校验、按租约回写终态、镜像回退规则。
真实沙箱执行与数据库事务仍需独立集成验证，本文件不宣称端到端已验收。
"""
import sys
import types
import unittest
from unittest import mock

try:
    import pymysql  # noqa: F401
except ImportError:
    # 本机未装驱动时仍可跑纯逻辑单测；测试不会发起任何数据库连接
    stub = types.ModuleType("pymysql")
    stub.cursors = types.SimpleNamespace(DictCursor=object)
    stub.connect = lambda **_: (_ for _ in ()).throw(RuntimeError("unit tests use FakeDB"))
    sys.modules["pymysql"] = stub

import worker
import judge
import db


class FakeCfg:
    platform_native = True
    native_batch_size = 2
    native_lease_seconds = 60
    native_retry_limit = 3
    native_poll_sec = 1
    native_image_cpp = "judge-cpp:test"
    native_image_c = None
    native_image_java = None
    native_image_python = None
    native_time_multiplier = 2.0
    native_memory_multiplier = 2.0
    native_compile_budget_sec = 20
    pool_enabled = 0


def make_worker():
    w = worker.Worker.__new__(worker.Worker)
    w.cfg = FakeCfg()
    w.db = mock.Mock()
    w.redis = None
    w.last_claim = 0.0
    w.last_recover = 0.0
    w.last_native_reap = 0.0
    return w


def submission(**over):
    sub = {
        "submission_id": 7,
        "problem_id": 11,
        "language_key": "cpp",
        "source_code": b"int main(){}",
        "time_limit_ms": 1000,
        "memory_limit_mb": 256,
        "total_score": 100,
        "lease_token": "token-7",
        "cases": [
            {"case_no": 1, "input_data": b"1 2\n", "expected_output": b"3\n", "score": 60},
            {"case_no": 2, "input_data": "4 5\n", "expected_output": "9\n", "score": 40},
        ],
    }
    sub.update(over)
    return sub


class NativeHelpersTest(unittest.TestCase):
    def test_oversized_case_set_is_rejected_without_judging(self):
        cfg = types.SimpleNamespace(max_cases=64, pool_enabled=False)
        with mock.patch.object(judge, "_judge_bindmount") as run:
            status, score, rows, error = judge.judge_submission(cfg, 1, "", [{}] * 65, {}, {})
        self.assertEqual((status, score, rows), ("RE", 0, []))
        self.assertIn("拒绝截断", error)
        run.assert_not_called()

    def test_renew_native_only_extends_live_owned_lease(self):
        database = db.DB.__new__(db.DB)
        database.cfg = FakeCfg()
        conn = mock.MagicMock()
        cur = conn.cursor.return_value.__enter__.return_value
        database._conn = mock.Mock(return_value=conn)
        cur.rowcount = 1
        self.assertTrue(database.renew_native(7, "token-7", 60))
        sql, args = cur.execute.call_args.args
        self.assertIn("lease_token=%s", sql)
        self.assertIn("lease_until > UTC_TIMESTAMP()", sql)
        self.assertEqual(args, (60, 7, "token-7"))
        conn.close.assert_called_once()

    def test_warm_pool_only_warms_configured_languages(self):
        cfg = types.SimpleNamespace(
            pool_enabled=True, pool_warm_langs=("cpp", "c", "python", "java", "bad"),
            pool_size=1, container_memory="512m", container_cpus=1,
            native_image_cpp="judge-cpp:test", native_image_c="judge-c:test",
            native_image_python="judge-python:test", native_compile_budget_sec=20,
            native_time_multiplier=2.0, native_memory_multiplier=2.0)
        fake_pool = mock.Mock()
        with mock.patch.object(worker, "get_pool", return_value=fake_pool):
            warmed = worker.warm_pool(cfg)
        self.assertEqual(warmed, ["cpp", "c", "python"])
        self.assertEqual(fake_pool.ensure.call_args_list, [
            mock.call("cpp", "judge-cpp:test"),
            mock.call("c", "judge-c:test"),
            mock.call("python", "judge-python:test"),
        ])

    def test_warm_pool_disabled_does_nothing(self):
        cfg = types.SimpleNamespace(pool_enabled=False)
        with mock.patch.object(worker, "get_pool") as get_pool:
            self.assertEqual(worker.warm_pool(cfg), [])
        get_pool.assert_not_called()

    def test_constructor_initializes_reap_clock(self):
        with mock.patch.object(worker, "DB"):
            w = worker.Worker(FakeCfg())
        self.assertEqual(w.last_native_reap, 0.0)
        w.db.fail_exhausted_native.return_value = None
        w.native_reap()
        w.db.fail_exhausted_native.assert_called_once_with(3)

    def test_cases_are_built_from_snapshot_and_decode_bytes(self):
        cases = worker.native_cases(submission())
        self.assertEqual(cases[0], {"case_id": 1, "input": "1 2\n",
                                    "expected_output": "3\n", "score": 60})
        self.assertEqual(cases[1]["input"], "4 5\n")

    def test_problem_uses_snapshot_limits(self):
        self.assertEqual(worker.native_problem(submission()),
                         {"language": "cpp", "time_limit": 1000, "memory_limit": 256})

    def test_image_falls_back_to_deployment_convention(self):
        cfg = FakeCfg()
        self.assertEqual(worker.native_lang_cfg(cfg, "cpp")["image_name"], "judge-cpp:test")
        self.assertEqual(worker.native_lang_cfg(cfg, "c")["image_name"], "judge-cpp:test")
        self.assertEqual(worker.native_lang_cfg(cfg, "python")["image_name"], "judge-python:latest")


class ProcessNativeTest(unittest.TestCase):
    def test_unsupported_language_is_rejected_without_judging(self):
        w = make_worker()
        with mock.patch.object(worker, "judge_submission") as judge:
            w.process_native(submission(language_key="ruby"))
        judge.assert_not_called()
        args = w.db.save_native_result.call_args[0]
        self.assertEqual(args[0], 7)
        self.assertEqual(args[1], "token-7")
        self.assertEqual(args[2], "RE")

    def test_missing_snapshot_cases_is_rejected_without_judging(self):
        w = make_worker()
        with mock.patch.object(worker, "judge_submission") as judge:
            w.process_native(submission(cases=[]))
        judge.assert_not_called()
        self.assertEqual(w.db.save_native_result.call_args[0][2], "RE")

    def test_result_is_written_with_lease_token(self):
        w = make_worker()
        w.db.save_native_result.return_value = True
        rows = [{"case_id": 1, "status": "AC", "exec_time": 3, "exec_memory": 10, "score": 60}]
        with mock.patch.object(worker, "judge_submission",
                               return_value=("WA", 60, rows, None)) as judge:
            w.process_native(submission())
        judge.assert_called_once()
        cfg, sid, code, cases, problem, lang_cfg = judge.call_args[0]
        self.assertEqual(sid, 7)
        self.assertEqual(code, "int main(){}")
        self.assertEqual(len(cases), 2)
        self.assertEqual(problem["time_limit"], 1000)
        self.assertEqual(lang_cfg["image_name"], "judge-cpp:test")
        w.db.save_native_result.assert_called_once_with(7, "token-7", "WA", 60, rows, None)

    def _process_with_heartbeat(self, renew_result=None, renew_error=None, lease_already_lost=False):
        """在评测结束后同步执行一次心跳，避免真实等待和线程竞态。"""
        w = make_worker()
        stop_heartbeat = mock.MagicMock()
        stop_heartbeat.wait.side_effect = [False, True]
        lease_lost = mock.MagicMock()
        if lease_already_lost:
            lease_lost.is_set.return_value = True
        elif renew_result is False or renew_error is not None:
            lease_lost.is_set.side_effect = [True]
        else:
            lease_lost.is_set.side_effect = [False, True]
        if renew_error is not None:
            w.db.renew_native.side_effect = renew_error
        else:
            w.db.renew_native.return_value = renew_result
        executed = []

        class FakeThread:
            def __init__(self, target, **_kwargs):
                self.target = target

            def start(self):
                executed.append(False)

            def join(self, timeout=None):
                executed.append(True)
                self.target()

        with mock.patch.object(worker.threading, "Event", side_effect=[stop_heartbeat, lease_lost]), \
                mock.patch.object(worker.threading, "Thread", FakeThread), \
                mock.patch.object(worker, "judge_submission", return_value=("AC", 100, [], None)):
            w.process_native(submission())
        return w, lease_lost, executed

    def test_failed_renewal_marks_lease_lost_and_discards_result(self):
        w, lease_lost, executed = self._process_with_heartbeat(renew_result=False)
        w.db.renew_native.assert_called_once_with(7, "token-7", 60)
        lease_lost.set.assert_called_once()
        w.db.save_native_result.assert_not_called()
        self.assertEqual(executed, [False, True])

    def test_renewal_exception_discards_result(self):
        w, lease_lost, _ = self._process_with_heartbeat(renew_error=RuntimeError("db unavailable"))
        lease_lost.set.assert_called_once()
        w.db.save_native_result.assert_not_called()

    def test_already_lost_lease_never_writes_result(self):
        w, _, _ = self._process_with_heartbeat(lease_already_lost=True)
        w.db.save_native_result.assert_not_called()

    def test_live_lease_still_writes_result(self):
        w, lease_lost, _ = self._process_with_heartbeat(renew_result=True)
        lease_lost.set.assert_not_called()
        w.db.save_native_result.assert_called_once_with(7, "token-7", "AC", 100, [], None)


class SandboxResultParsingTest(unittest.TestCase):
    """沙箱结果协议校验：异常或缺项不得被当成 AC 计分。"""

    CASES = [
        {"case_id": 1, "input": "1\n", "expected_output": "1\n", "score": 60},
        {"case_id": 2, "input": "2\n", "expected_output": "2\n", "score": 40},
    ]

    def test_all_ac_sums_full_score_in_case_order(self):
        data = {"compile_ok": 1, "cases": [
            {"case_id": 1, "status": "AC", "exec_time_ms": 3, "exec_memory_kb": 10},
            {"case_id": 0, "status": "AC", "exec_time_ms": 5, "exec_memory_kb": 20},
        ]}
        status, score, rows, err = judge._to_rows(self.CASES, data, "")
        self.assertEqual((status, score, err), ("AC", 100, None))
        self.assertEqual([r["case_id"] for r in rows], [1, 2])
        self.assertEqual([r["score"] for r in rows], [60, 40])

    def test_first_non_ac_decides_overall_and_zeroes_score(self):
        data = {"compile_ok": 1, "cases": [
            {"case_id": 0, "status": "WA", "exec_time_ms": 3, "exec_memory_kb": 10},
            {"case_id": 1, "status": "AC", "exec_time_ms": 5, "exec_memory_kb": 20},
        ]}
        status, score, rows, err = judge._to_rows(self.CASES, data, "")
        self.assertEqual((status, score, err), ("WA", 40, None))
        self.assertEqual(rows[0]["score"], 0)

    def test_missing_case_result_is_rejected(self):
        data = {"compile_ok": 1, "cases": [
            {"case_id": 0, "status": "AC", "exec_time_ms": 1, "exec_memory_kb": 1},
        ]}
        status, score, rows, err = judge._to_rows(self.CASES, data, "")
        self.assertEqual((status, score), ("RE", 0))
        self.assertTrue(err)
        self.assertEqual(len(rows), 2)

    def test_duplicated_case_id_is_rejected_instead_of_double_scoring(self):
        data = {"compile_ok": 1, "cases": [
            {"case_id": 0, "status": "AC", "exec_time_ms": 1, "exec_memory_kb": 1},
            {"case_id": 0, "status": "AC", "exec_time_ms": 1, "exec_memory_kb": 1},
        ]}
        self.assertEqual(judge._to_rows(self.CASES, data, "")[:2], ("RE", 0))

    def test_out_of_range_case_id_is_rejected(self):
        data = {"compile_ok": 1, "cases": [
            {"case_id": 0, "status": "AC", "exec_time_ms": 1, "exec_memory_kb": 1},
            {"case_id": 9, "status": "AC", "exec_time_ms": 1, "exec_memory_kb": 1},
        ]}
        self.assertEqual(judge._to_rows(self.CASES, data, "")[:2], ("RE", 0))

    def test_unknown_status_or_negative_metrics_is_rejected(self):
        for bad in ({"case_id": 1, "status": "OK", "exec_time_ms": 1, "exec_memory_kb": 1},
                    {"case_id": 1, "status": "AC", "exec_time_ms": -1, "exec_memory_kb": 1},
                    {"case_id": 1, "status": "AC", "exec_time_ms": 1, "exec_memory_kb": -5},
                    {"case_id": 1, "status": "AC", "exec_time_ms": "1", "exec_memory_kb": 1},
                    {"case_id": 1, "status": "AC", "exec_time_ms": True, "exec_memory_kb": 1}):
            with self.subTest(bad=bad):
                data = {"compile_ok": 1, "cases": [
                    {"case_id": 0, "status": "AC", "exec_time_ms": 1, "exec_memory_kb": 1}, bad]}
                self.assertEqual(judge._to_rows(self.CASES, data, "")[:2], ("RE", 0))

    def test_non_integer_case_id_is_rejected(self):
        for bad_id in ("0", 0.0, True, None):
            with self.subTest(bad_id=bad_id):
                data = {"compile_ok": 1, "cases": [
                    {"case_id": 0, "status": "AC"}, {"case_id": bad_id, "status": "AC"}]}
                self.assertEqual(judge._to_rows(self.CASES, data, "")[:2], ("RE", 0))

    def test_missing_metrics_default_to_zero_not_failure(self):
        """计时/内存仅用于展示，缺失按 0 记录，不因此判 RE。"""
        data = {"compile_ok": 1, "cases": [
            {"case_id": 0, "status": "AC"},
            {"case_id": 1, "status": "AC", "exec_time_ms": 2, "exec_memory_kb": 3}]}
        status, score, rows, err = judge._to_rows(self.CASES, data, "")
        self.assertEqual((status, score, err), ("AC", 100, None))
        self.assertEqual((rows[0]["exec_time"], rows[0]["exec_memory"]), (0, 0))

    def test_unknown_compile_flag_is_not_treated_as_success(self):
        for bad in ({"cases": [{"case_id": 0, "status": "AC"}]},
                    {"compile_ok": 2, "cases": []},
                    {"compile_ok": "1", "cases": []},
                    {"compile_ok": None, "cases": []}):
            with self.subTest(bad=bad):
                self.assertEqual(judge._to_rows(self.CASES, bad, "")[:2], ("RE", 0))

    def test_zero_compile_flag_with_string_error_still_reports_ce(self):
        self.assertEqual(judge._to_rows(
            self.CASES, {"compile_ok": 0, "compile_error": None}, "")[:2], ("CE", 0))

    def test_compile_failure_short_circuits_to_ce(self):
        status, score, rows, err = judge._to_rows(
            self.CASES, {"compile_ok": 0, "compile_error": "boom", "cases": []}, "")
        self.assertEqual((status, score, rows), ("CE", 0, []))
        self.assertIn("boom", err)

    def test_non_dict_payload_and_non_list_cases_are_rejected(self):
        self.assertEqual(judge._to_rows(self.CASES, ["AC"], "")[:2], ("RE", 0))
        self.assertEqual(judge._to_rows(
            self.CASES, {"compile_ok": 1, "cases": "AC"}, "")[:2], ("RE", 0))


class SandboxPrivilegeArgsTest(unittest.TestCase):
    def test_mem_mode_rejects_unknown_value(self):
        cfg = types.SimpleNamespace(mem_mode="cgroup2")
        with self.assertRaises(ValueError):
            judge._sandbox_mem_mode(cfg)

    def test_cgroup_mode_grants_sys_admin_and_host_cgroup_mount(self):
        cfg = types.SimpleNamespace(mem_mode="cgroup")
        args = judge._sandbox_privilege_args(cfg, "cgroup")
        self.assertEqual(args[:2], ["--cap-add", "SYS_ADMIN"])
        self.assertIn("--cgroupns", args)
        self.assertIn("/sys/fs/cgroup:/sys/fs/cgroup:rw", args)

    def test_rlimit_mode_does_not_mount_host_cgroup(self):
        cfg = types.SimpleNamespace(mem_mode="rlimit")
        args = judge._sandbox_privilege_args(cfg, "rlimit")
        self.assertEqual(args, ["--cap-add", "SYS_ADMIN", "--security-opt", "apparmor=unconfined"])
        self.assertNotIn("/sys/fs/cgroup:/sys/fs/cgroup:rw", args)

    def test_both_execution_paths_use_the_same_privilege_args(self):
        pool_cfg = types.SimpleNamespace(
            docker_bin="docker", mem_mode="cgroup", out_limit_bytes=1024,
            nsj_no_pivotroot=None, nsj_disable_proc=None)
        pooled = judge.PooledContainer(pool_cfg, "cpp", "judge-cpp:test")._run_cmd()
        expected = judge._sandbox_privilege_args(pool_cfg, "cgroup")
        start = pooled.index("--cap-add")
        self.assertEqual(pooled[start:start + len(expected)], expected)

    def test_container_resources_default_to_512m_and_one_cpu(self):
        cfg = types.SimpleNamespace()
        self.assertEqual(judge._container_resource_args(cfg), [
            "--memory", "512m", "--memory-swap", "512m", "--cpus", "1"])

    def test_container_resources_are_configurable_and_validated(self):
        cfg = types.SimpleNamespace(container_memory="768m", container_cpus=0.75)
        self.assertEqual(judge._container_resource_args(cfg), [
            "--memory", "768m", "--memory-swap", "768m", "--cpus", "0.75"])
        for bad in (types.SimpleNamespace(container_memory="", container_cpus=1),
                    types.SimpleNamespace(container_memory="512m", container_cpus=0)):
            with self.assertRaises(ValueError):
                judge._container_resource_args(bad)

    def test_pool_uses_shared_resource_limits(self):
        cfg = types.SimpleNamespace(
            docker_bin="docker", mem_mode="rlimit", out_limit_bytes=1024,
            nsj_no_pivotroot=None, nsj_disable_proc=None)
        cmd = judge.PooledContainer(cfg, "python", "judge-python:test")._run_cmd()
        start = cmd.index("--memory")
        self.assertEqual(cmd[start:start + 6], judge._container_resource_args(cfg))

    def test_stdout_queue_returns_ready_line(self):
        container = judge.PooledContainer(types.SimpleNamespace(), "python", "img")
        container.proc = mock.Mock()
        container.proc.poll.return_value = None
        container._stdout_q.put('{"ready": true}\n')
        self.assertEqual(container._readline(0.1), '{"ready": true}')

    def test_stdout_closed_is_error_not_silent_timeout(self):
        container = judge.PooledContainer(types.SimpleNamespace(), "python", "img")
        container.proc = mock.Mock()
        container.proc.poll.return_value = None
        container._stdout_thread = object()
        container._stdout_q.put(None)
        with self.assertRaisesRegex(RuntimeError, "stdout"):
            container._readline(0.1)

    def test_stdout_timeout_returns_none(self):
        container = judge.PooledContainer(types.SimpleNamespace(), "python", "img")
        container.proc = mock.Mock()
        container.proc.poll.return_value = None
        container._stdout_thread = object()
        self.assertIsNone(container._readline(0.01))

    def test_boot_timeout_closes_failed_container(self):
        container = judge.PooledContainer(types.SimpleNamespace(), "python", "img")
        container._run_cmd = mock.Mock(return_value=["docker", "run"])
        container.proc = mock.Mock()
        container.proc.poll.return_value = None
        container.cfg.pool_boot_timeout = 1
        container._readline = mock.Mock(return_value=None)
        container.close = mock.Mock()
        with mock.patch.object(judge.subprocess, "Popen", return_value=container.proc):
            with self.assertRaisesRegex(RuntimeError, "握手失败"):
                container.start()
        container.close.assert_called_once()


class RecordingCursor:
    """记录 SQL 文本与参数的假游标，不连接数据库。"""

    def __init__(self, fetchone_value=None, rowcounts=None):
        self.sqls = []
        self.params = []
        self._fetchone = fetchone_value
        self._rowcounts = rowcounts
        self.rowcount = 1

    def execute(self, sql, args=()):
        self.sqls.append(" ".join(sql.split()))
        self.params.append(args)
        if self._rowcounts is not None:
            idx = len(self.sqls) - 1
            self.rowcount = self._rowcounts[idx] if idx < len(self._rowcounts) else 1

    def executemany(self, sql, seq):
        self.sqls.append(" ".join(sql.split()))
        self.params.append(seq)
        # 模拟 PyMySQL：逐条执行并累计受影响行数
        seq = list(seq)
        if self._rowcounts is not None:
            idx = len(self.sqls) - 1
            override = self._rowcounts[idx] if idx < len(self._rowcounts) else None
            self.rowcount = len(seq) if override is None else override
        else:
            self.rowcount = len(seq)

    def fetchone(self):
        return self._fetchone

    def fetchall(self):
        return []

    def __enter__(self):
        return self

    def __exit__(self, *a):
        return False


class RecordingConn:
    def __init__(self, cur):
        self._cur = cur

    def cursor(self):
        return self._cur

    def begin(self):
        pass

    def commit(self):
        pass

    def rollback(self):
        pass

    def close(self):
        pass


class SubmissionCaseSchemaTest(unittest.TestCase):
    """双表 legacy 与单表 unified 的读写分支隔离验证（纯 SQL 捕获，不连库）。"""

    def _read_sql(self, schema):
        d = db.DB(types.SimpleNamespace(submission_case_schema=schema))
        cur = RecordingCursor()
        d._native_case_rows(cur, 7)
        return cur.sqls[0]

    def test_legacy_snapshot_reads_judge_case_table(self):
        sql = self._read_sql("legacy")
        self.assertIn("programming_submission_judge_case", sql)
        self.assertIn("score", sql)
        self.assertNotIn("status IS NULL", sql)

    def test_unified_snapshot_reads_merged_table_with_null_status(self):
        sql = self._read_sql("unified")
        self.assertIn("FROM programming_submission_case", sql)
        self.assertIn("expected_score", sql)
        self.assertIn("status IS NULL", sql)

    def test_legacy_result_write_uses_delete_insert(self):
        d = db.DB(types.SimpleNamespace(submission_case_schema="legacy"))
        cur = RecordingCursor(fetchone_value={"total_score": 100})
        with mock.patch.object(d, "_conn", return_value=RecordingConn(cur)):
            won = d.save_native_result(7, "tok", "AC", 100, [
                {"case_id": 1, "status": "AC", "exec_time": 3, "exec_memory": 10, "score": 100}])
        self.assertTrue(won)
        self.assertTrue(any(s.startswith("DELETE FROM programming_submission_case") for s in cur.sqls))
        self.assertTrue(any(s.startswith("INSERT INTO programming_submission_case") for s in cur.sqls))

    def test_result_write_requires_live_lease_for_lock_and_update(self):
        d = db.DB(types.SimpleNamespace(submission_case_schema="legacy"))
        cur = RecordingCursor(fetchone_value={"total_score": 100})
        with mock.patch.object(d, "_conn", return_value=RecordingConn(cur)):
            won = d.save_native_result(7, "tok", "AC", 100, [])
        self.assertTrue(won)
        lock_sql = cur.sqls[0]
        update_sql = next(s for s in cur.sqls if s.startswith("UPDATE programming_submission SET"))
        self.assertIn("lease_token=%s", lock_sql)
        self.assertIn("lease_until > UTC_TIMESTAMP()", lock_sql)
        self.assertTrue(lock_sql.endswith("FOR UPDATE"))
        self.assertIn("lease_token=%s", update_sql)
        self.assertIn("lease_until > UTC_TIMESTAMP()", update_sql)

    def test_expired_or_foreign_lease_cannot_publish_result(self):
        d = db.DB(types.SimpleNamespace(submission_case_schema="legacy"))
        cur = RecordingCursor(fetchone_value=None)
        with mock.patch.object(d, "_conn", return_value=RecordingConn(cur)):
            won = d.save_native_result(7, "foreign-token", "AC", 100, [])
        self.assertFalse(won)
        self.assertEqual(len(cur.sqls), 1, "锁未取得时不得写终态或用例明细")

    def test_failed_conditional_update_rolls_back_case_details(self):
        d = db.DB(types.SimpleNamespace(submission_case_schema="legacy"))
        # SELECT 成功，但终态 UPDATE 的 affected rows 为 0：模拟租约在锁内失效/被抢占。
        cur = RecordingCursor(fetchone_value={"total_score": 100}, rowcounts=[1, 0])
        with mock.patch.object(d, "_conn", return_value=RecordingConn(cur)):
            won = d.save_native_result(7, "tok", "AC", 100, [
                {"case_id": 1, "status": "AC", "exec_time": 3, "exec_memory": 10, "score": 100}])
        self.assertFalse(won)
        self.assertFalse(any(s.startswith(("DELETE", "INSERT")) for s in cur.sqls))

    def test_unified_result_write_updates_snapshot_in_place(self):
        d = db.DB(types.SimpleNamespace(submission_case_schema="unified"))
        cur = RecordingCursor(fetchone_value={"total_score": 100})
        with mock.patch.object(d, "_conn", return_value=RecordingConn(cur)):
            won = d.save_native_result(7, "tok", "WA", 60, [
                {"case_id": 1, "status": "AC", "exec_time": 3, "exec_memory": 10, "score": 60}])
        self.assertTrue(won)
        updates = [s for s in cur.sqls if s.startswith("UPDATE programming_submission_case")]
        self.assertEqual(len(updates), 1)
        self.assertIn("status IS NULL", updates[0])
        self.assertFalse(any(s.startswith("DELETE") for s in cur.sqls))

    def test_unified_write_rejects_missing_snapshot_row(self):
        d = db.DB(types.SimpleNamespace(submission_case_schema="unified"))
        # executemany 累计受影响行数(0) 与 case_rows 数量(1) 不符 → 整体回滚
        cur = RecordingCursor(fetchone_value={"total_score": 100}, rowcounts=[1, 1, 0])
        with mock.patch.object(d, "_conn", return_value=RecordingConn(cur)):
            won = d.save_native_result(7, "tok", "WA", 60, [
                {"case_id": 1, "status": "AC", "exec_time": 3, "exec_memory": 10, "score": 60}])
        self.assertFalse(won)

    # ---------- 批量领取与回写优化 ----------

    def test_attach_native_cases_batches_in_one_query(self):
        d = db.DB(types.SimpleNamespace(submission_case_schema="unified"))
        cur = RecordingCursor()
        org_fetchall = cur.fetchall
        cur.fetchall = lambda: [
            {"submission_id": 1, "case_no": 0, "input_data": b"i", "expected_output": b"o",
             "expected_score": 60, "score": 60},
            {"submission_id": 1, "case_no": 1, "input_data": b"i", "expected_output": b"o",
             "expected_score": 40, "score": 40},
            {"submission_id": 2, "case_no": 0, "input_data": b"i", "expected_output": b"o",
             "expected_score": 100, "score": 100},
        ]
        subs = [{"submission_id": 1}, {"submission_id": 2}, {"submission_id": 3}]
        try:
            d._attach_native_cases(cur, subs)
        finally:
            cur.fetchall = org_fetchall
        # 单次查询，IN 覆盖整批
        self.assertEqual(len(cur.sqls), 1)
        sql = cur.sqls[0]
        self.assertIn("IN (", sql)
        # 按 submission_id 分发，空快照的提交仍带空 list
        self.assertEqual(len(subs[0]["cases"]), 2)
        self.assertEqual(len(subs[1]["cases"]), 1)
        self.assertEqual(subs[2]["cases"], [])

    def test_batch_write_missing_row_rolls_back(self):
        d = db.DB(types.SimpleNamespace(submission_case_schema="unified"))
        # 期望 2 行原地回写，但实际只更新了 1 行（缺快照/重复 case_no）→ 整体回滚
        cur = RecordingCursor(fetchone_value={"total_score": 100}, rowcounts=[1, 1, 1])
        with mock.patch.object(d, "_conn", return_value=RecordingConn(cur)):
            won = d.save_native_result(7, "tok", "WA", 60, [
                {"case_id": 1, "status": "AC", "exec_time": 3, "exec_memory": 10, "score": 60},
                {"case_id": 2, "status": "AC", "exec_time": 3, "exec_memory": 10, "score": 40}])
        self.assertFalse(won)


if __name__ == "__main__":
    unittest.main()

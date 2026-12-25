# -*- coding: utf-8 -*-
"""judge-worker 数据访问层：MySQL 为真相源 + 终态幂等回写。

约定：
- 读用短连接 + DictCursor；写 submission 终态用显式事务，
  以「条件 UPDATE 抢占中间态」的结果决定是否写 submission_case，
  只有把 PENDING/COMPILING 改成终态的那一方才落明细，从而保证幂等、防重复消费覆盖。
"""
import pymysql
import uuid


class DB:
    def __init__(self, cfg):
        self.cfg = cfg

    def _conn(self, autocommit=True):
        if not self.cfg.mysql_password:
            raise RuntimeError("未设置 MYSQL_PASSWORD 环境变量：worker 不再内置默认数据库口令，请显式注入")
        return pymysql.connect(
            host=self.cfg.mysql_host,
            port=self.cfg.mysql_port,
            user=self.cfg.mysql_user,
            password=self.cfg.mysql_password,
            database=self.cfg.mysql_db,
            charset="utf8mb4",
            cursorclass=pymysql.cursors.DictCursor,
            autocommit=autocommit,
            connect_timeout=5,
        )

    # ------------------------------ 读 ------------------------------
    def _one(self, sql, args=()):
        conn = self._conn()
        try:
            with conn.cursor() as cur:
                cur.execute(sql, args)
                return cur.fetchone()
        finally:
            conn.close()

    def _all(self, sql, args=()):
        conn = self._conn()
        try:
            with conn.cursor() as cur:
                cur.execute(sql, args)
                return cur.fetchall()
        finally:
            conn.close()

    # ----------------------- 平台原生提交队列 -----------------------
    def _native_case_rows(self, cur, submission_id):
        """读取提交时冻结的用例快照。

        legacy: programming_submission_judge_case(case_no,input_data,expected_output,score)
        unified: programming_submission_case(case_no,input_data,expected_output,
                 expected_score,status NULL 表示未判题)
        两种模式下用例内容一致，只在表名和满分列名上不同。
        """
        if getattr(self.cfg, "submission_case_schema", "legacy") == "unified":
            cur.execute(
                "SELECT case_no,input_data,expected_output,expected_score AS score "
                "FROM programming_submission_case "
                "WHERE submission_id=%s AND status IS NULL ORDER BY case_no",
                (submission_id,))
        else:
            cur.execute(
                "SELECT case_no,input_data,expected_output,score FROM programming_submission_judge_case "
                "WHERE submission_id=%s ORDER BY case_no", (submission_id,))
        return cur.fetchall()

    def _attach_native_cases(self, cur, submissions):
        """一次查询取回整批提交的快照用例，避免逐条 N+1 查询。

        两种 schema 的用例内容一致，仅表名/满分列/未判题过滤不同。
        返回按 submission_id 分组的 dict；无快照的提交不会出现在结果中，
        由上层 process_native 按「缺少用例快照」标记 RE。
        """
        if not submissions:
            return {}
        ids = [int(s["submission_id"]) for s in submissions]
        placeholders = ",".join(["%s"] * len(ids))
        if getattr(self.cfg, "submission_case_schema", "legacy") == "unified":
            cur.execute(
                "SELECT submission_id,case_no,input_data,expected_output,expected_score AS score "
                "FROM programming_submission_case "
                "WHERE submission_id IN (" + placeholders + ") AND status IS NULL "
                "ORDER BY submission_id,case_no", ids)
        else:
            cur.execute(
                "SELECT submission_id,case_no,input_data,expected_output,score "
                "FROM programming_submission_judge_case "
                "WHERE submission_id IN (" + placeholders + ") "
                "ORDER BY submission_id,case_no", ids)
        grouped = {}
        for row in cur.fetchall():
            grouped.setdefault(int(row["submission_id"]), []).append(row)
        for sub in submissions:
            sub["cases"] = grouped.get(int(sub["submission_id"]), [])
        return grouped

    def claim_native(self, limit, lease_seconds, retry_limit):
        """MySQL is the queue of record. SKIP LOCKED avoids workers blocking each other."""
        conn = self._conn(autocommit=False)
        token = uuid.uuid4().hex
        try:
            with conn.cursor() as cur:
                conn.begin()
                cur.execute(
                    "SELECT submission_id FROM programming_submission "
                    "WHERE (status='QUEUED' OR (status='RUNNING' AND lease_until < UTC_TIMESTAMP())) "
                    "AND attempts < %s "
                    "ORDER BY submission_id LIMIT %s FOR UPDATE SKIP LOCKED",
                    (retry_limit, limit))
                ids = [row["submission_id"] for row in cur.fetchall()]
                if not ids:
                    conn.commit()
                    return []
                placeholders = ",".join(["%s"] * len(ids))
                cur.execute(
                    "UPDATE programming_submission SET status='RUNNING',attempts=attempts+1,"
                    "lease_token=%s,lease_until=DATE_ADD(UTC_TIMESTAMP(),INTERVAL %s SECOND),started_at=COALESCE(started_at,UTC_TIMESTAMP()) "
                    "WHERE submission_id IN (" + placeholders + ") AND attempts < %s",
                    [token, lease_seconds, *ids, retry_limit])
                cur.execute(
                    "SELECT submission_id,problem_id,language_key,source_code,time_limit_ms,memory_limit_mb,total_score,lease_token "
                    "FROM programming_submission WHERE lease_token=%s AND status='RUNNING'", (token,))
                submissions = cur.fetchall()
                self._attach_native_cases(cur, submissions)
                conn.commit()
                return submissions
        except Exception:
            conn.rollback()
            raise
        finally:
            conn.close()

    def renew_native(self, submission_id, lease_token, lease_seconds):
        """续租仅允许当前令牌且未过期的 RUNNING 提交；过期后不得复活。"""
        conn = self._conn()
        try:
            with conn.cursor() as cur:
                cur.execute(
                    "UPDATE programming_submission SET "
                    "lease_until=DATE_ADD(UTC_TIMESTAMP(),INTERVAL %s SECOND) "
                    "WHERE submission_id=%s AND lease_token=%s AND status='RUNNING' "
                    "AND lease_until > UTC_TIMESTAMP()",
                    (lease_seconds, submission_id, lease_token))
                return cur.rowcount == 1
        finally:
            conn.close()

    def save_native_result(self, submission_id, lease_token, status, score, case_rows, log_text=None):
        """Only the current lease owner may atomically publish terminal status and case details."""
        if status not in {"AC", "WA", "TLE", "MLE", "RE", "CE"}:
            raise ValueError("invalid judge status")
        conn = self._conn(autocommit=False)
        try:
            with conn.cursor() as cur:
                conn.begin()
                cur.execute("SELECT total_score FROM programming_submission WHERE submission_id=%s AND lease_token=%s AND status='RUNNING' AND lease_until > UTC_TIMESTAMP() FOR UPDATE", (submission_id, lease_token))
                row = cur.fetchone()
                if not row:
                    conn.rollback()
                    return False
                total = int(row["total_score"])
                bounded = max(0, min(int(score), total))
                cur.execute(
                    "UPDATE programming_submission SET status=%s,score=%s,compile_log=%s,finished_at=UTC_TIMESTAMP(),lease_token=NULL,lease_until=NULL "
                    "WHERE submission_id=%s AND lease_token=%s AND status='RUNNING' AND lease_until > UTC_TIMESTAMP()",
                    (status, bounded, (log_text or "")[:16000] or None, submission_id, lease_token))
                if cur.rowcount != 1:
                    conn.rollback()
                    return False
                if getattr(self.cfg, "submission_case_schema", "legacy") == "unified":
                    # 单表模式：按 case_no 原地回写，快照行已存在（提交时冻结），不得删除/新增。
                    # executemany 减少往返；MySQL/PyMySQL 汇总 affected rows，必须与结果行数一致，
                    # 否则整笔事务回滚，避免缺快照或重复 case_no 导致部分结果落库。
                    if case_rows:
                        cur.executemany(
                            "UPDATE programming_submission_case "
                            "SET status=%s,exec_time_ms=%s,exec_memory_kb=%s,score=%s "
                            "WHERE submission_id=%s AND case_no=%s AND status IS NULL",
                            [(r["status"], max(0, int(r["exec_time"])),
                              max(0, int(r["exec_memory"])), max(0, int(r["score"])),
                              submission_id, int(r["case_id"])) for r in case_rows])
                        if cur.rowcount != len(case_rows):
                            conn.rollback()
                            return False
                else:
                    cur.execute("DELETE FROM programming_submission_case WHERE submission_id=%s", (submission_id,))
                    if case_rows:
                        cur.executemany(
                            "INSERT INTO programming_submission_case(submission_id,case_no,status,exec_time_ms,exec_memory_kb,score) VALUES(%s,%s,%s,%s,%s,%s)",
                            [(submission_id, int(r["case_id"]), r["status"], max(0, int(r["exec_time"])), max(0, int(r["exec_memory"])), max(0, int(r["score"]))) for r in case_rows])
                conn.commit()
                return True
        except Exception:
            conn.rollback()
            raise
        finally:
            conn.close()

    def fail_exhausted_native(self, retry_limit):
        """排队或租约过期且重试次数已耗尽的提交置 RE；返回受影响行数。"""
        conn = self._conn()
        try:
            with conn.cursor() as cur:
                cur.execute(
                    "UPDATE programming_submission SET status='RE',compile_log=%s,finished_at=UTC_TIMESTAMP(),"
                    "lease_token=NULL,lease_until=NULL "
                    "WHERE attempts >= %s AND (status='QUEUED' OR (status='RUNNING' AND lease_until < UTC_TIMESTAMP()))",
                    ("判题重试次数已达上限", retry_limit))
                return cur.rowcount
        finally:
            conn.close()

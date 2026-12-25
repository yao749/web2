# -*- coding: utf-8 -*-
"""在 3307 隔离库 web2_v2_baseline 上验证 baseline_v2 单表(unified)提交用例链路。

只读验证脚本：所有写在单个事务内完成，最后无条件 ROLLBACK，验证库不留数据。
覆盖 unified 模式三步：
  1. 提交时冻结快照：programming_submission_case 写入 expected_score + status=NULL，
     total_score 由 SUM(expected_score) 得到。
  2. worker 领取：从单表读 status IS NULL 的快照（模拟 db._native_case_rows 的 unified 分支）。
  3. 判题回写：按 case_no 原地 UPDATE，校验受影响行数；缺行应导致失败。
  4. 学生查询：只返回 status IS NOT NULL 的行（模拟 Rust find_practice_submission 的 unified 过滤）。

不连接 3306、不改 schema、不改配置、不跑沙箱。需要 pymysql 与 3307 上的 root 连接。
"""
import sys
import uuid

try:
    import pymysql
except ImportError:
    print("SKIP: 未安装 pymysql，无法执行隔离库验证")
    sys.exit(0)


def main():
    conn = pymysql.connect(
        host="127.0.0.1", port=3307, user="root", database="web2_v2_baseline",
        charset="utf8mb4", cursorclass=pymysql.cursors.DictCursor, autocommit=False)
    token = uuid.uuid4().hex
    uid = "vtest_" + token[:12]
    checks = []

    def check(name, cond, detail=""):
        checks.append((name, bool(cond), detail))
        print(("  PASS " if cond else "  FAIL ") + name + (" :: " + detail if detail else ""))

    try:
        with conn.cursor() as cur:
            conn.begin()
            tid = "vt_" + token[:12]
            cur.execute(
                "INSERT INTO user(user_id,password,real_name,school,role) VALUES(%s,'x','vtest','vschool','TEACHER')",
                (tid,))
            cur.execute(
                "INSERT INTO user(user_id,password,real_name,school,role) VALUES(%s,'x','vtest','vschool','STUDENT')",
                (uid,))
            cur.execute("INSERT INTO course(course_id,title,teacher_id,subject,visible) VALUES(%s,'vtest',%s,'信息技术',1)",
                        (uid, tid))
            cur.execute(
                "INSERT INTO programming_problem(title,difficulty,time_limit_ms,memory_limit_mb,language_key,is_public,creator_id) "
                "VALUES('vtest',1,1000,256,'cpp',0,%s)", (uid,))
            pid = cur.lastrowid
            cur.execute(
                "INSERT INTO programming_submission(student_id,problem_id,course_id,request_key,source_hash,language_key,source_code,time_limit_ms,memory_limit_mb,status,score,total_score) "
                "VALUES(%s,%s,%s,%s,UNHEX(REPEAT('AB',32)),'cpp',%s,1000,256,'QUEUED',0,0)",
                (uid, pid, uid, token, b"int main(){}"))
            sid = cur.lastrowid

            print("[1] 提交时冻结快照（status=NULL）")
            cases = [(0, "1 2\n", "3\n", 60), (1, "4 5\n", "9\n", 40)]
            for case_no, inp, exp, score in cases:
                cur.execute(
                    "INSERT INTO programming_submission_case(submission_id,case_no,input_data,expected_output,expected_score,status) "
                    "VALUES(%s,%s,%s,%s,%s,NULL)", (sid, case_no, inp.encode(), exp.encode(), score))
            cur.execute(
                "UPDATE programming_submission SET total_score=(SELECT COALESCE(SUM(expected_score),0) "
                "FROM programming_submission_case WHERE submission_id=%s) WHERE submission_id=%s", (sid, sid))
            cur.execute("SELECT total_score FROM programming_submission WHERE submission_id=%s", (sid,))
            check("total_score = SUM(expected_score) = 100", cur.fetchone()["total_score"] == 100)

            print("[2] worker 领取：读 status IS NULL 快照")
            cur.execute(
                "SELECT case_no,input_data,expected_output,expected_score AS score FROM programming_submission_case "
                "WHERE submission_id=%s AND status IS NULL ORDER BY case_no", (sid,))
            snapshot = cur.fetchall()
            check("读到 2 条未判题快照", len(snapshot) == 2, "实际 %d" % len(snapshot))
            check("快照满分序列 [60,40]", [r["score"] for r in snapshot] == [60, 40])

            print("[3] 判题回写：按 case_no 原地 UPDATE")
            cur.execute(
                "UPDATE programming_submission SET status='RUNNING',attempts=attempts+1,lease_token=%s,"
                "lease_until=DATE_ADD(UTC_TIMESTAMP(),INTERVAL 60 SECOND) WHERE submission_id=%s", (token, sid))
            results = [(0, "AC", 3, 10, 60), (1, "AC", 4, 12, 40)]
            all_ok = True
            for case_no, status, et, em, score in results:
                cur.execute(
                    "UPDATE programming_submission_case SET status=%s,exec_time_ms=%s,exec_memory_kb=%s,score=%s "
                    "WHERE submission_id=%s AND case_no=%s AND status IS NULL",
                    (status, et, em, score, sid, case_no))
                all_ok = all_ok and cur.rowcount == 1
            check("2 条快照均原地回写成功（affected=1）", all_ok)
            cur.execute(
                "UPDATE programming_submission SET status='AC',score=100,compile_log=NULL,"
                "finished_at=UTC_TIMESTAMP(),lease_token=NULL,lease_until=NULL WHERE submission_id=%s AND lease_token=%s AND status='RUNNING'",
                (sid, token))
            check("终态提交回写 affected=1", cur.rowcount == 1)

            print("[4] 学生查询：只返回 status IS NOT NULL")
            cur.execute(
                "SELECT case_no,status,exec_time_ms,exec_memory_kb,score FROM programming_submission_case "
                "WHERE submission_id=%s AND status IS NOT NULL ORDER BY case_no", (sid,))
            shown = cur.fetchall()
            check("结果 2 条", len(shown) == 2, "实际 %d" % len(shown))
            check("得分 [60,40]", [r["score"] for r in shown] == [60, 40])

            print("[5] 缺快照行回写应失败（模拟 worker 的 affected 校验）")
            cur.execute(
                "UPDATE programming_submission_case SET status='AC',score=100 "
                "WHERE submission_id=%s AND case_no=99 AND status IS NULL", (sid,))
            check("不存在的 case_no 回写 affected=0", cur.rowcount == 0)
    finally:
        conn.rollback()
        conn.close()

    failed = [n for n, ok, _ in checks if not ok]
    print("\n=== RESULT: %d/%d passed ===" % (len(checks) - len(failed), len(checks)))
    if failed:
        print("FAILED:", failed)
        sys.exit(1)
    print("验证库已回滚，未留数据。")


if __name__ == "__main__":
    main()

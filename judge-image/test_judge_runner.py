#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""评测内核回归测试（设计 6.12）。

覆盖 judge_runner 中与判题正确性直接相关的纯函数：
  - normalize   ：CRLF/LF 归一、行内多空白折叠、首尾空白、去尾部空行
  - _float_eq   ：浮点 1e-6 容差（绝对 + 相对）
  - compare     ：行数不等 / 空白差异 / 浮点误差 / token 数不一致
以及多语言 _LANG_SPECS 的源文件名与命令映射、JUDGE_LANG 环境变量选择。

不依赖任何第三方库，直接用标准库 unittest 运行：
    python -m unittest discover -s judge-image -p "test_*.py" -v
或在 judge-image 目录内：
    python -m unittest test_judge_runner -v
"""
import importlib
import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import judge_runner  # noqa: E402


class NormalizeTest(unittest.TestCase):
    """行/空白归一：判题比对的第一步。"""

    def test_crlf_and_cr_become_lf(self):
        self.assertEqual(judge_runner.normalize("1 2\r\n3\r\n4"), ["1 2", "3", "4"])
        self.assertEqual(judge_runner.normalize("a\rb"), ["a", "b"])

    def test_collapse_inner_whitespace_and_tabs(self):
        self.assertEqual(judge_runner.normalize("a   b\tc"), ["a b c"])

    def test_strip_leading_and_trailing_spaces(self):
        self.assertEqual(judge_runner.normalize("   x   "), ["x"])

    def test_drop_trailing_blank_lines(self):
        # 末尾多余空行不应影响比对（许多选手代码末尾多打一个换行）
        self.assertEqual(judge_runner.normalize("x\n\n\n"), ["x"])

    def test_empty_input(self):
        self.assertEqual(judge_runner.normalize(""), [])

    def test_inner_blank_line_preserved(self):
        # 中间空行是有效内容，不能被吞掉
        self.assertEqual(judge_runner.normalize("a\n\nb"), ["a", "", "b"])


class FloatEqTest(unittest.TestCase):
    """浮点比对：绝对 1e-6 或相对 1e-6 之内视为相等。"""

    def test_within_absolute_epsilon(self):
        self.assertTrue(judge_runner._float_eq("1.0", "1.0000001"))
        self.assertTrue(judge_runner._float_eq("3.1415926", "3.1415927"))

    def test_outside_epsilon(self):
        self.assertFalse(judge_runner._float_eq("1.0", "1.1"))

    def test_exact_integer_strings(self):
        self.assertTrue(judge_runner._float_eq("100", "100.0"))

    def test_relative_tolerance_large_values(self):
        # 1e6 量级下 diff=0.5 落在相对 1e-6*1e6=1.0 之内
        self.assertTrue(judge_runner._float_eq("1000000.0", "1000000.5"))

    def test_non_numeric_returns_false(self):
        self.assertFalse(judge_runner._float_eq("abc", "1"))


class CompareTest(unittest.TestCase):
    """整体输出比对：行数 + 逐 token。"""

    def test_identical(self):
        self.assertTrue(judge_runner.compare("1 2\n3\n", "1 2\n3\n"))

    def test_trailing_newline_ignored(self):
        self.assertTrue(judge_runner.compare("1 2\n3\n", "1 2\n3"))

    def test_crlf_vs_lf_ignored(self):
        self.assertTrue(judge_runner.compare("1 2\r\n3\r\n", "1 2\n3\n"))

    def test_inner_whitespace_collapsed(self):
        self.assertTrue(judge_runner.compare("1   2\n3", "1 2\n3"))

    def test_float_tolerance_in_line(self):
        self.assertTrue(judge_runner.compare("3.1415926\n", "3.1415927\n"))

    def test_line_count_mismatch_is_wa(self):
        self.assertFalse(judge_runner.compare("1\n2\n", "1\n2\n3\n"))

    def test_token_count_mismatch_is_wa(self):
        self.assertFalse(judge_runner.compare("1 2 3\n", "1 2\n"))

    def test_value_difference_is_wa(self):
        self.assertFalse(judge_runner.compare("1 2\n", "1 3\n"))

    def test_inner_blank_line_mismatch_is_wa(self):
        self.assertFalse(judge_runner.compare("a\n\nb", "a\nb"))

    def test_mixed_number_and_text(self):
        self.assertTrue(judge_runner.compare("sum= 10 ok\n", "sum=  10   ok"))


class LangSpecsTest(unittest.TestCase):
    """多语言映射：源文件名 / 编译命令 / 运行命令。"""

    def test_source_file_names(self):
        specs = judge_runner._LANG_SPECS
        self.assertEqual(specs["cpp"]["src"], "main.cpp")
        self.assertEqual(specs["c"]["src"], "main.c")
        self.assertEqual(specs["java"]["src"], "Main.java")
        self.assertEqual(specs["python"]["src"], "main.py")

    def test_python_needs_no_compile(self):
        self.assertIsNone(judge_runner._LANG_SPECS["python"]["compile"])

    def test_cpp_compile_uses_gnu_17(self):
        cmd = judge_runner._LANG_SPECS["cpp"]["compile"]("main.cpp", "a.out")
        self.assertEqual(cmd[0], "g++")
        self.assertIn("-std=gnu++17", cmd)
        self.assertEqual(cmd[-1], "a.out")

    def test_c_compile_uses_gcc_gnu_17(self):
        cmd = judge_runner._LANG_SPECS["c"]["compile"]("main.c", "a.out")
        self.assertEqual(cmd[0], "gcc")
        self.assertIn("-std=gnu17", cmd)
        self.assertEqual(cmd[-1], "a.out")

    def test_java_compile_and_run(self):
        specs = judge_runner._LANG_SPECS["java"]
        comp = specs["compile"]("Main.java", "Main")
        self.assertEqual(comp[0], "javac")
        self.assertIn("-encoding", comp)
        run = specs["run"]("Main.java", "Main")
        self.assertEqual(run[0], "java")
        self.assertIn("/work", run)

    def test_python_run_command(self):
        run = judge_runner._LANG_SPECS["python"]["run"]("/code/main.py", "a.out")
        self.assertEqual(run[0], "python3")
        self.assertEqual(run[1], "/code/main.py")


class LangEnvWiringTest(unittest.TestCase):
    """JUDGE_LANG 环境变量应决定 LANG / SPEC / CODE / disable_proc 默认值。"""

    def _reload_with(self, lang):
        os.environ["JUDGE_LANG"] = lang
        return importlib.reload(judge_runner)

    def tearDown(self):
        os.environ.pop("JUDGE_LANG", None)
        os.environ.pop("NSJ_DISABLE_PROC", None)
        importlib.reload(judge_runner)

    def test_python_lang(self):
        m = self._reload_with("python")
        self.assertEqual(m.LANG, "python")
        self.assertEqual(m.CODE, "/code/main.py")
        self.assertIsNone(m.SPEC["compile"])
        # 非 java 语言默认关闭 /proc（WSL2 适配）
        self.assertTrue(m.NSJ_DISABLE_PROC)

    def test_java_lang_keeps_proc(self):
        m = self._reload_with("java")
        self.assertEqual(m.CODE, "/code/Main.java")
        self.assertTrue(m.NSJ_DISABLE_PROC)

    def test_unknown_lang_has_no_spec(self):
        m = self._reload_with("rust")
        self.assertIsNone(m.SPEC)


if __name__ == "__main__":
    unittest.main(verbosity=2)

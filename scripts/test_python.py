"""Run the Python client's tests from the repository root and fail when one is skipped.

A test skips itself when an optional dependency is missing. Here that is an
error, because the run would pass without having checked anything.
"""

import sys
import unittest

suite = unittest.defaultTestLoader.discover("pymentisdb/tests")
result = unittest.TextTestRunner().run(suite)
for test, reason in result.skipped:
    print(f"SKIPPED {test}: {reason}", file=sys.stderr)
sys.exit(not result.wasSuccessful() or bool(result.skipped) or result.testsRun == 0)

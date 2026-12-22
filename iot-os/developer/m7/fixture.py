# SPDX-License-Identifier: MPL-2.0
"""Compatibility import for legacy host tests."""
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from tests.fixtures.fixture import *

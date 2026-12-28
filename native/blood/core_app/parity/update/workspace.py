"""A copy of the Blood workspace that programs can be built from."""

import pathlib
import shutil

WORKSPACE = pathlib.Path(__file__).resolve().parents[3]


def copy_workspace(copy):
    """`blood build` leaves out files named `*_test.blood`, so the copy has none."""
    shutil.rmtree(copy, ignore_errors=True)
    shutil.copytree(WORKSPACE, copy, ignore=shutil.ignore_patterns(".blood", "out", "target"))
    for path in copy.rglob("*_test.blood"):
        path.rename(path.with_name(path.stem + "_module.blood"))

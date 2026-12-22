"""Checking a SheetSage2 folder named by the page runs nothing in a folder that is not one."""

import tempfile
import unittest
from pathlib import Path
from unittest import mock

from acemusic.cover import library


class CoverSetupTest(unittest.TestCase):
    def test_a_folder_without_sheetsage2_runs_nothing(self):
        with tempfile.TemporaryDirectory() as temp:
            folder = Path(temp)
            python = library.environment_python(folder)
            python.parent.mkdir(parents=True)
            python.write_text("#!/bin/sh\nexit 1\n")
            sheetsage = library.SheetSage2()
            with mock.patch.object(library.subprocess, "run") as run, mock.patch.object(library.settings, "update") as update:
                state = sheetsage.check(folder)
            run.assert_not_called()
            update.assert_not_called()
            self.assertFalse(state["ready"])
            self.assertEqual(state["missing"], [f"SheetSage2/{name}" for name in library.INSTALL_FILES])
            self.assertIs(sheetsage.checked, state)

    def test_a_sheetsage2_folder_is_checked_by_its_runner(self):
        with tempfile.TemporaryDirectory() as temp:
            folder = Path(temp).resolve()
            (folder / "SheetSage2").mkdir()
            for name in library.INSTALL_FILES:
                (folder / "SheetSage2" / name).touch()
            sheetsage = library.SheetSage2()
            with mock.patch.object(library.SheetSage2, "run", return_value={"ok": True}) as run, mock.patch.object(
                library.settings, "update"
            ) as update:
                state = sheetsage.check(folder)
            run.assert_called_once_with(folder, "--check")
            update.assert_called_once_with(sheetsage2=str(folder))
            self.assertTrue(state["ready"])


if __name__ == "__main__":
    unittest.main()

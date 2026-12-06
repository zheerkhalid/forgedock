"""Tests for scripts/install_options.py: python -m unittest tests/test_install_options.py"""

import importlib.util
import json
import os
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
SPEC = importlib.util.spec_from_file_location(
    "install_options", os.path.join(HERE, "..", "scripts", "install_options.py")
)
io = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(io)

ISS = r'''
; comment
[Setup]
AppName=DemoForge
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
CloseApplications=no
AppMutex=DemoForge-running

[Tasks]
; All off by default
Name: "contextmenu"; Description: "Add an ""DemoForge"" submenu"; GroupDescription: "Explorer (only for you):"; Flags: unchecked
Name: "contextmenu\email"; Description: "Include ""Compress and email"""; Flags: unchecked dontinheritcheck
Name: "startup"; Description: "Start {#AppName} with Windows"; GroupDescription: "Options:"; Flags: checkedonce
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Components]
Name: "main"; Description: "Program files"; Types: full compact

[Files]
Source: "x.exe"; DestDir: "{app}"
'''

CODE = r'''
[Setup]
AppName=X
CloseApplications=no

[Code]
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  ResultCode: Integer;
  Exe: String;
begin
  Result := '';
  Exe := ExpandConstant('{app}\X.exe');
  if FileExists(Exe) then
  begin
    Exec(Exe, '--quit', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
    Sleep(1500);
  end;
end;
'''


class ParseTests(unittest.TestCase):
    def test_entry_fields_handles_doubled_quotes(self):
        f = io.entry_fields('Name: "a"; Description: "say ""hi"""; Flags: unchecked')
        self.assertEqual(f, {"name": "a", "description": 'say "hi"', "flags": "unchecked"})

    def test_options(self):
        tasks, components, silent = io.options_for({"id": "demoforge", "name": "DemoForge"}, ISS)
        self.assertEqual(
            tasks,
            [
                {"task": "contextmenu", "label": 'Add an "DemoForge" submenu', "default": False,
                 "group": "Explorer (only for you)"},
                {"task": "contextmenu\\email", "label": 'Include "Compress and email"', "default": False,
                 "parent": "contextmenu", "flags": ["dontinheritcheck"]},
                {"task": "startup", "label": "Start DemoForge with Windows", "default": True,
                 "group": "Options", "flags": ["checkedonce"]},
                {"task": "desktopicon", "label": "Create a desktop shortcut", "default": True,
                 "group": "Additional shortcuts"},
            ],
        )
        self.assertEqual(components, [{"component": "main", "label": "Program files", "types": "full compact"}])
        self.assertEqual(silent["privileges"], "lowest")
        self.assertFalse(silent["close_applications"])
        self.assertTrue(silent["use_previous_tasks"])
        self.assertTrue(silent["app_mutex"])
        self.assertEqual(silent["overrides_allowed"], "dialog")
        self.assertEqual(silent["args"], io.SILENT_ARGS)

    def test_defaults_when_setup_is_silent_on_them(self):
        _, _, silent = io.options_for({"id": "x", "name": "X"}, "[Setup]\nAppName=X\n")
        self.assertEqual(silent["privileges"], "admin")  # Inno's default
        self.assertTrue(silent["close_applications"])
        self.assertTrue(silent["use_previous_tasks"])

    def test_setup_that_quits_the_running_app(self):
        code = CODE
        _, _, silent = io.options_for({"id": "x", "name": "X"}, code)
        self.assertTrue(silent["quits_app"])
        self.assertFalse(silent["close_applications"])
        # Stopping only a background part (EventForge's --stop-watch) is not enough.
        _, _, silent = io.options_for({"id": "x", "name": "X"}, code.replace("--quit", "--stop-watch"))
        self.assertNotIn("quits_app", silent)
        # Commented out, or no PrepareToInstall at all.
        _, _, silent = io.options_for({"id": "x", "name": "X"}, code.replace("    Exec(", "    // Exec("))
        self.assertNotIn("quits_app", silent)
        _, _, silent = io.options_for({"id": "x", "name": "X"}, ISS)
        self.assertNotIn("quits_app", silent)

    def test_catalog_is_in_sync_with_the_generator(self):
        with open(os.path.join(HERE, "..", "catalog.json"), encoding="utf-8") as f:
            cat = json.load(f)
        for app in cat["apps"]:
            if app.get("status") == "available":
                self.assertIn("install_options", app, app["id"])
                self.assertEqual(app["silent"]["args"], io.SILENT_ARGS, app["id"])


if __name__ == "__main__":
    unittest.main()

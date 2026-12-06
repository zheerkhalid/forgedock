"""Regenerates each Forge app's installer options in catalog.json from its
Inno Setup script, so ForgeDock's install panel matches the setup.

For every app in catalog.json it reads the app's .iss: the local copy in
..\\<id>\\installer\\*.iss (SnapForge lives in "faststone capture clone"),
or, when there is none, installer/<Name>.iss from the app's GitHub repository.
From it it takes:

- [Tasks]: name, Description (cleaned into plain language), GroupDescription,
  Flags (unchecked / checkedonce / exclusive / dontinheritcheck / restart);
- [Components], if any (none of the apps has one today);
- PrivilegesRequired, PrivilegesRequiredOverridesAllowed, CloseApplications,
  RestartApplications, UsePreviousTasks (Inno's default: yes).

Usage:  python scripts/install_options.py [--check]
  --check   only report whether catalog.json is up to date (exit code 1 if not)
"""

import json
import os
import re
import sys
import urllib.request

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
DESKTOP = os.path.dirname(ROOT)
CATALOG = os.path.join(ROOT, "catalog.json")
LOCAL_DIRS = {"snapforge": "faststone capture clone"}

SILENT_ARGS = "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /CLOSEAPPLICATIONS /RESTARTAPPLICATIONS"

# Inno's built-in messages used as task descriptions.
CM = {
    "{cm:CreateDesktopIcon}": "Create a desktop shortcut",
    "{cm:CreateQuickLaunchIcon}": "Create a Quick Launch shortcut",
    "{cm:AdditionalIcons}": "Additional shortcuts",
}


def read_iss(app):
    """(text, source) of the app's .iss, local first."""
    folder = os.path.join(DESKTOP, LOCAL_DIRS.get(app["id"], app["id"]), "installer")
    if os.path.isdir(folder):
        for name in sorted(os.listdir(folder)):
            if name.lower().endswith(".iss"):
                path = os.path.join(folder, name)
                with open(path, encoding="utf-8-sig", errors="replace") as f:
                    return f.read(), os.path.relpath(path, DESKTOP)
    repo = app.get("repo", "")
    if not repo.startswith("zheerkhalid/"):
        return None, None
    url = f"https://raw.githubusercontent.com/{repo}/main/installer/{app['name']}.iss"
    try:
        with urllib.request.urlopen(url, timeout=20) as r:
            return r.read().decode("utf-8-sig", errors="replace"), url
    except Exception as e:  # noqa: BLE001 - reported, not fatal
        print(f"  {app['id']}: no .iss found ({e})", file=sys.stderr)
        return None, None


def sections(text):
    """{section name (lower case): [lines]} without comments and blanks."""
    out, current = {}, None
    for raw in text.splitlines():
        line = raw.strip()
        if not line or line.startswith(";") or line.startswith("//"):
            continue
        m = re.match(r"^\[([A-Za-z]+)\]$", line)
        if m:
            current = m.group(1).lower()
            out.setdefault(current, [])
            continue
        if current:
            out[current].append(line)
    return out


def entry_fields(line):
    '''Parses `Name: "x"; Description: "a ""b"""; Flags: unchecked`.'''
    fields, i, n = {}, 0, len(line)
    while i < n:
        m = re.match(r"\s*([A-Za-z]+)\s*:\s*", line[i:])
        if not m:
            break
        key = m.group(1).lower()
        i += m.end()
        if i < n and line[i] == '"':
            i += 1
            value = []
            while i < n:
                if line[i] == '"':
                    if i + 1 < n and line[i + 1] == '"':
                        value.append('"')
                        i += 2
                        continue
                    i += 1
                    break
                value.append(line[i])
                i += 1
            fields[key] = "".join(value)
            j = line.find(";", i)
            i = n if j < 0 else j + 1
        else:
            j = line.find(";", i)
            fields[key] = (line[i:] if j < 0 else line[i:j]).strip()
            i = n if j < 0 else j + 1
    return fields


def setup_value(secs, key, default=""):
    for line in secs.get("setup", []):
        m = re.match(rf"^{key}\s*=\s*(.*)$", line, re.IGNORECASE)
        if m:
            return m.group(1).strip()
    return default


def clean(text, app_name):
    text = CM.get(text.strip(), text.strip())
    for k, v in CM.items():
        text = text.replace(k, v)
    text = text.replace("{#AppName}", app_name).replace("{#MyAppName}", app_name)
    text = re.sub(r"\s+", " ", text).strip()
    return text.rstrip(":").strip()


def yes(v, default):
    v = (v or "").strip().lower()
    if not v:
        return default
    return v in ("yes", "true", "1", "force")


def options_for(app, text):
    secs = sections(text)
    tasks = []
    for line in secs.get("tasks", []):
        f = entry_fields(line)
        name = f.get("name", "").strip()
        if not name:
            continue
        flags = [x for x in f.get("flags", "").lower().split() if x]
        opt = {
            "task": name,
            "label": clean(f.get("description", name), app["name"]),
            "default": "unchecked" not in flags,
        }
        group = clean(f.get("groupdescription", ""), app["name"])
        if group:
            opt["group"] = group
        if "\\" in name:
            opt["parent"] = name.rsplit("\\", 1)[0]
        extra = [x for x in flags if x in ("checkedonce", "exclusive", "dontinheritcheck", "restart")]
        if extra:
            opt["flags"] = extra
        tasks.append(opt)
    components = []
    for line in secs.get("components", []):
        f = entry_fields(line)
        if f.get("name"):
            components.append(
                {
                    "component": f["name"],
                    "label": clean(f.get("description", f["name"]), app["name"]),
                    "types": f.get("types", ""),
                }
            )
    silent = {
        "args": SILENT_ARGS,
        "privileges": setup_value(secs, "PrivilegesRequired", "admin").lower(),
        "close_applications": yes(setup_value(secs, "CloseApplications"), True),
        "restart_applications": yes(setup_value(secs, "RestartApplications"), True),
        "use_previous_tasks": yes(setup_value(secs, "UsePreviousTasks"), True),
    }
    overrides = setup_value(secs, "PrivilegesRequiredOverridesAllowed").lower()
    if overrides:
        silent["overrides_allowed"] = overrides
    if setup_value(secs, "AppMutex"):
        silent["app_mutex"] = True
    if quits_running_app(text):
        silent["quits_app"] = True
    return tasks, components, silent


def quits_running_app(text):
    """True when the setup's PrepareToInstall asks a running copy of the app
    to exit (Exec of the app's EXE in {app} with '--quit'), so an update can go
    ahead while the app is open even with CloseApplications=no."""
    m = re.search(
        r"function\s+PrepareToInstall\b(.*?)^end;", text, re.IGNORECASE | re.DOTALL | re.MULTILINE
    )
    if not m:
        return False
    body = "\n".join(l for l in m.group(1).splitlines() if not l.strip().startswith("//"))
    return bool(
        re.search(r"\{app\}\\[^']+\.exe", body, re.IGNORECASE)
        and re.search(r"\bExec\s*\([^;]*'--quit'", body, re.IGNORECASE)
    )


def main():
    check = "--check" in sys.argv
    with open(CATALOG, encoding="utf-8") as f:
        original = f.read()
    cat = json.loads(original)
    for app in cat["apps"]:
        if app.get("status") != "available":
            continue
        text, source = read_iss(app)
        if text is None:
            continue
        tasks, components, silent = options_for(app, text)
        app["install_options"] = tasks
        if components:
            app["install_components"] = components
        else:
            app.pop("install_components", None)
        app["silent"] = silent
        labels = ", ".join(f"{t['task']}{'' if t['default'] else ' (off)'}" for t in tasks)
        print(f"{app['id']:<13} {silent['privileges']:<7} {labels}   [{source}]")
    updated = json.dumps(cat, indent=2, ensure_ascii=False) + "\n"
    if check:
        if updated != original:
            print("catalog.json is out of date: run scripts/install_options.py", file=sys.stderr)
            return 1
        print("catalog.json is up to date.")
        return 0
    if updated != original:
        with open(CATALOG, "w", encoding="utf-8", newline="\n") as f:
            f.write(updated)
        print("catalog.json updated.")
    else:
        print("catalog.json already up to date.")
    return 0


if __name__ == "__main__":
    sys.exit(main())

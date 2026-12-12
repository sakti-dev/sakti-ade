#!/usr/bin/env bash
set -euo pipefail
if [[ $# != 1 ]]; then
  echo 'Usage: scripts/dot-zip.sh <output.zip>' >&2
  exit 2
fi
python3 - "$1" <<'PY'
import pathlib
import subprocess
import sys
import zipfile

root = pathlib.Path(subprocess.check_output(['git', 'rev-parse', '--show-toplevel'], text=True).strip())
out = pathlib.Path(sys.argv[1]).resolve()
if out.suffix != '.zip':
    raise SystemExit('Output must end with .zip')
if out.exists():
    raise SystemExit(f'Refusing to overwrite {out}')
paths = subprocess.check_output(['git', '-C', str(root), 'ls-files', '--cached', '--others', '--exclude-standard', '-z']).split(b'\0')
excluded = {'.git', '.dot', '.direnv', 'node_modules', 'target', '.nsh', 'result'}
out.parent.mkdir(parents=True, exist_ok=True)
count = 0
try:
    with zipfile.ZipFile(out, 'x', compression=zipfile.ZIP_DEFLATED) as archive:
        for name in sorted(set(p.decode() for p in paths if p)):
            relative = pathlib.PurePosixPath(name)
            source = root / name
            if excluded.intersection(relative.parts) or relative.name == '.env' or relative.name.startswith('.env.'):
                continue
            if source.is_symlink() or not source.is_file() or source.resolve() == out:
                continue
            archive.write(source, arcname=name)
            count += 1
except BaseException:
    out.unlink(missing_ok=True)
    raise
print(f'{out}: {count} files, {out.stat().st_size} bytes')
PY

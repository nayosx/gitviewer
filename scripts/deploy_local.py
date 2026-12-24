#!/usr/bin/env python3
"""Conservative local macOS deployment; no user data or running app is replaced."""
import argparse
import datetime
import hashlib
import json
import os
from pathlib import Path
import shutil
import signal
import sqlite3
import subprocess
import sys
import time
import uuid

ROOT = Path(__file__).resolve().parent.parent
NAME = "GitViewerRust"
BACKUPS = Path.home() / "Library/Application Support/GitViewerRust/deploy-backups"
DATABASE = Path.home() / "Library/Application Support/git_diff_ui/git_diff_ui.sqlite"
TARGET_DIR = Path(os.environ.get('CARGO_TARGET_DIR', ROOT / 'target'))
if not TARGET_DIR.is_absolute():
    TARGET_DIR = ROOT / TARGET_DIR
ARTIFACT = TARGET_DIR / 'release/GitViewerRust.app'
JOURNAL = BACKUPS / 'transaction.json'


def run(*args, capture=False):
    return subprocess.run(args, check=True, text=True, stdout=subprocess.PIPE if capture else None,
                          stderr=subprocess.PIPE if capture else None).stdout


def installations():
    return [p for p in (Path('/Applications') / f'{NAME}.app', Path.home() / 'Applications' / f'{NAME}.app') if p.is_dir()]


def install_path(value, allow_missing=False):
    if value:
        p = Path(value).expanduser().absolute()
    else:
        found = installations()
        if len(found) != 1:
            raise RuntimeError('No se identificó una instalación única; usa --install RUTA.')
        p = found[0]
    if p.suffix != '.app' or (not p.is_dir() and not (allow_missing and not p.exists())) or p.is_symlink():
        raise RuntimeError(f'Bundle instalado inválido: {p}')
    if ROOT == p or ROOT in p.parents:
        raise RuntimeError('La instalación no puede estar dentro del repositorio.')
    return p


def process_ids():
    # Failure to inspect processes is not evidence that the app is stopped.
    out = run('/bin/ps', '-axo', 'pid=,comm=', capture=True)
    ids = []
    for line in out.splitlines():
        parts = line.strip().split(None, 1)
        if len(parts) == 2:
            binary = Path(parts[1]).name
            if binary in (NAME, 'git') or binary.startswith('git-'):
                ids.append(int(parts[0]))
    return ids


def require_stopped():
    ids = process_ids()
    if ids:
        raise RuntimeError(f'Hay procesos GitViewerRust o Git activos ({ids}). Ciérralos de forma segura y vuelve a intentar; no se forzará su cierre.')


def digest_tree(path):
    digest = hashlib.sha256()
    for entry in sorted(path.rglob('*'), key=lambda p: p.relative_to(path).as_posix()):
        rel = entry.relative_to(path).as_posix()
        st = entry.lstat()
        if entry.is_symlink():
            kind = 'link'; content = os.readlink(entry).encode()
        elif entry.is_file():
            kind = 'file'; content = None
        elif entry.is_dir():
            kind = 'dir'; content = b''
        else:
            raise RuntimeError(f'Tipo de archivo inesperado: {entry}')
        digest.update(f'{kind}\0{rel}\0{st.st_mode & 0o7777:o}\0'.encode())
        if content is not None:
            digest.update(content)
        else:
            with entry.open('rb') as stream:
                for chunk in iter(lambda: stream.read(1024 * 1024), b''):
                    digest.update(chunk)
        digest.update(b'\0')
    return digest.hexdigest()


def validate_bundle(path):
    executable = path / 'Contents/MacOS' / NAME
    plist = path / 'Contents/Info.plist'
    if not executable.is_file() or not os.access(executable, os.X_OK) or not plist.is_file():
        raise RuntimeError(f'Estructura de bundle inválida: {path}')
    run('/usr/bin/plutil', '-lint', str(plist), capture=True)
    identifier = run('/usr/libexec/PlistBuddy', '-c', 'Print :CFBundleIdentifier', str(plist), capture=True).strip()
    if identifier != 'com.gitdiffui.gitviewerrust':
        raise RuntimeError(f'Identificador de bundle inesperado: {identifier}')
    architecture = run('/usr/bin/uname', '-m', capture=True).strip()
    run('/usr/bin/lipo', str(executable), '-verify_arch', architecture, capture=True)
    run('/usr/bin/codesign', '--verify', '--deep', '--strict', str(path), capture=True)
    return digest_tree(path)


def signing_team(path):
    result = subprocess.run(['/usr/bin/codesign', '-dv', '--verbose=4', str(path)],
                            check=True, text=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    for line in result.stderr.splitlines():
        if line.startswith('TeamIdentifier='):
            return line.partition('=')[2]
    return None


def available_space(path, amount):
    existing = path
    while not existing.exists():
        existing = existing.parent
    if shutil.disk_usage(existing).free < amount:
        raise RuntimeError(f'Espacio insuficiente en {existing}; se necesitan al menos {amount} bytes.')


def bundle_size(path):
    return sum(p.lstat().st_size for p in path.rglob('*') if p.is_file() and not p.is_symlink())


def write_journal(data):
    temp = JOURNAL.with_suffix('.tmp')
    with temp.open('w') as stream:
        json.dump(data, stream, indent=2)
        stream.flush()
        os.fsync(stream.fileno())
    os.replace(temp, JOURNAL)


def recover_interrupted(path):
    if not JOURNAL.exists():
        return False
    data = json.loads(JOURNAL.read_text())
    previous = Path(data['previous'])
    if data['installation'] != str(path) or previous.parent != path.parent or not previous.name.startswith('.' + path.name + '.previous-'):
        raise RuntimeError('El registro de transacción no corresponde a esta instalación; inspección manual necesaria.')
    require_stopped()
    if not previous.is_dir() and path.is_dir():
        validate_bundle(path)
        JOURNAL.unlink()
        print('[OK] La transacción se interrumpió antes del reemplazo; la instalación sigue intacta.')
        return True
    if not previous.is_dir():
        raise RuntimeError(f'No se encuentra la instalación anterior: {previous}; inspección manual necesaria.')
    validate_bundle(previous)
    if path.exists():
        failed = path.parent / ('.' + path.name + '.interrupted-' + uuid.uuid4().hex)
        os.rename(path, failed)
    os.rename(previous, path)
    validate_bundle(path)
    JOURNAL.unlink()
    print('[OK] Se restauró la instalación anterior tras una interrupción.')
    return True


def database_state():
    if not DATABASE.exists():
        return None
    with sqlite3.connect(f'{DATABASE.as_uri()}?mode=ro', uri=True, timeout=5) as db:
        result = db.execute('PRAGMA quick_check').fetchone()
        if result != ('ok',):
            raise RuntimeError(f'Comprobación SQLite fallida: {result}')
        return {name: db.execute(f'SELECT COUNT(*) FROM {name}').fetchone()[0]
                for name in ('settings', 'projects', 'git_shortcuts')}


def backup_bundle(path):
    BACKUPS.mkdir(mode=0o700, parents=True, exist_ok=True)
    os.chmod(BACKUPS, 0o700)
    backup = BACKUPS / (datetime.datetime.now().strftime('%Y-%m-%d_%H-%M-%S') + '_' + uuid.uuid4().hex[:8])
    backup.mkdir(mode=0o700)
    copied = backup / 'application.app'
    original_hash = validate_bundle(path)
    run('/usr/bin/ditto', str(path), str(copied))
    copied_hash = validate_bundle(copied)
    if original_hash != copied_hash:
        raise RuntimeError(f'El respaldo no coincide: {backup}')
    version = run('/usr/libexec/PlistBuddy', '-c', 'Print :CFBundleShortVersionString', str(path / 'Contents/Info.plist'), capture=True).strip()
    metadata = {'created': datetime.datetime.now(datetime.timezone.utc).isoformat(),
                'version': version, 'source_commit': None, 'os': sys.platform,
                'architecture': run('/usr/bin/uname', '-m', capture=True).strip(),
                'original_path': str(path), 'sha256': copied_hash, 'verified': True}
    (backup / 'metadata.json').write_text(json.dumps(metadata, indent=2) + '\n')
    (backup / 'SHA256SUMS').write_text(copied_hash + '  application.app\n')
    return backup


def verified_backups(path):
    matches = []
    if not BACKUPS.exists():
        return matches
    for backup in sorted(BACKUPS.iterdir(), reverse=True):
        try:
            meta = json.loads((backup / 'metadata.json').read_text())
            if meta['verified'] and meta['original_path'] == str(path) and validate_bundle(backup / 'application.app') == meta['sha256']:
                matches.append(backup)
        except (OSError, ValueError, KeyError, subprocess.CalledProcessError, RuntimeError):
            continue
    return matches


def build():
    require_stopped()
    run('/bin/bash', str(ROOT / 'scripts/package_macos.sh'))
    print('[OK] Build y paquete release', flush=True)
    validate_bundle(ARTIFACT)
    print('[OK] Bundle, arquitectura y firma validados', flush=True)


def replace(path, source):
    stage = path.parent / ('.' + path.name + '.new-' + uuid.uuid4().hex)
    previous = path.parent / ('.' + path.name + '.previous-' + uuid.uuid4().hex)
    moved = False
    try:
        source_hash = validate_bundle(source)
        run('/usr/bin/ditto', str(source), str(stage))
        if validate_bundle(stage) != source_hash:
            raise RuntimeError('El bundle preparado no coincide con el artefacto.')
        old_team, new_team = signing_team(path), signing_team(stage)
        if old_team not in (None, 'not set') and old_team != new_team:
            raise RuntimeError('La nueva firma no corresponde al equipo de la instalación anterior.')
        require_stopped()
        write_journal({'installation': str(path), 'previous': str(previous), 'stage': str(stage)})
        os.rename(path, previous)
        moved = True
        os.rename(stage, path)
        if validate_bundle(path) != source_hash:
            raise RuntimeError('La instalación reemplazada no coincide con el artefacto.')
        return previous
    except BaseException:
        if moved:
            # Never rename away a running application, even during rollback.
            require_stopped()
            if path.exists():
                failed = path.parent / ('.' + path.name + '.failed-' + uuid.uuid4().hex)
                os.rename(path, failed)
            os.rename(previous, path)
        if JOURNAL.exists():
            JOURNAL.unlink()
        raise
    finally:
        if stage.exists():
            shutil.rmtree(stage)


def smoke(path, before):
    executable = path / 'Contents/MacOS' / NAME
    log_dir = BACKUPS / 'logs'
    log_dir.mkdir(mode=0o700, parents=True, exist_ok=True)
    log_path = log_dir / (datetime.datetime.now().strftime('%Y-%m-%d_%H-%M-%S') + '.log')
    with log_path.open('ab') as log:
        proc = subprocess.Popen([str(executable)], stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
    time.sleep(4)
    if proc.poll() is not None:
        raise RuntimeError(f'La aplicación terminó al iniciar; registro: {log_path}')
    after = database_state()
    if before is not None and (after is None or any(after[k] < before[k] for k in before)):
        raise RuntimeError(f'Los datos persistentes no superaron la comprobación; registro: {log_path}')
    print(f'[OK] Proceso activo y SQLite accesible. Registro: {log_path}')
    print('[PENDIENTE] Confirma manualmente que la interfaz, proyectos y temas se muestran correctamente.')
    return proc


def main():
    parser = argparse.ArgumentParser(description='Despliegue local conservador de GitViewerRust en macOS')
    modes = parser.add_mutually_exclusive_group()
    for mode in ('safe', 'dry-run', 'build-only', 'rollback', 'status'):
        modes.add_argument('--' + mode, action='store_const', const=mode, dest='mode')
    parser.set_defaults(mode='safe')
    parser.add_argument('--install', help='Ruta completa del bundle instalado')
    parser.add_argument('--keep', type=int, default=3, help='Número de respaldos verificados que se conservan (mínimo 1)')
    args = parser.parse_args()
    if sys.platform != 'darwin':
        raise RuntimeError('Este despliegue solo es compatible con macOS; no se modificó ninguna instalación.')
    if args.mode == 'build-only':
        build(); return
    requested_path = args.install
    if args.mode == 'rollback' and not requested_path and JOURNAL.exists():
        requested_path = json.loads(JOURNAL.read_text())['installation']
    path = install_path(requested_path, allow_missing=args.mode == 'rollback' and JOURNAL.exists())
    print(f'Instalación: {path}')
    if args.mode == 'status':
        print(f'Respaldos verificados: {[str(p) for p in verified_backups(path)]}')
        if JOURNAL.exists(): print(f'Transacción interrumpida: {JOURNAL}')
        return
    if args.keep < 1:
        raise RuntimeError('--keep debe ser al menos 1.')
    if JOURNAL.exists() and args.mode != 'rollback':
        raise RuntimeError(f'Hay una transacción interrumpida: {JOURNAL}. Usa --rollback tras cerrar la aplicación.')
    print(f'Arquitectura: {run("/usr/bin/uname", "-m", capture=True).strip()}')
    print(f'Espacio disponible: {shutil.disk_usage(path.parent).free} bytes')
    require_stopped()
    if JOURNAL.exists() and args.mode == 'rollback':
        if recover_interrupted(path): return
    validate_bundle(path)
    if not os.access(path.parent, os.W_OK):
        raise RuntimeError('No hay permiso de escritura en el directorio de instalación.')
    before = database_state()
    estimated = bundle_size(path) * 2 + 16 * 1024 * 1024
    available_space(path.parent, estimated)
    available_space(BACKUPS, estimated)
    if args.mode == 'dry-run':
        print('Dry run: se compilaría, verificaría, respaldaría y reemplazaría el bundle; no se modificó la instalación.')
        return
    BACKUPS.mkdir(mode=0o700, parents=True, exist_ok=True)
    lock = BACKUPS / '.deploy-lock'
    try:
        lock.mkdir(mode=0o700)
    except FileExistsError:
        raise RuntimeError(f'Existe un bloqueo de despliegue: {lock}. Comprueba manualmente si otro despliegue sigue activo.')
    try:
        if args.mode == 'safe':
            build()
            source = ARTIFACT
        else:
            candidates = verified_backups(path)
            if not candidates:
                raise RuntimeError('No hay respaldo verificado para restaurar.')
            source = candidates[0] / 'application.app'
        backup = backup_bundle(path)
        print(f'[OK] Respaldo verificado: {backup}', flush=True)
        previous = replace(path, source)
        print(f'[OK] Reemplazo recuperable: {previous}', flush=True)
        try:
            smoke(path, before)
        except Exception:
            # A running app cannot be safely stopped by this script. Restore only if stopped.
            require_stopped()
            failed = path.parent / ('.' + path.name + '.failed-' + uuid.uuid4().hex)
            os.rename(path, failed)
            os.rename(previous, path)
            JOURNAL.unlink(missing_ok=True)
            print(f'[OK] Rollback: restaurada la instalación anterior; bundle fallido: {failed}', file=sys.stderr)
            raise
        JOURNAL.unlink(missing_ok=True)
        try:
            for obsolete in verified_backups(path)[args.keep:]:
                shutil.rmtree(obsolete)
        except OSError as exc:
            print(f'[AVISO] No se pudieron depurar respaldos antiguos: {exc}', file=sys.stderr)
        print(f'Respaldo: {backup}\nRollback: scripts/deploy-local.sh --rollback --install "{path}"')
    finally:
        lock.rmdir()


if __name__ == '__main__':
    try:
        signal.signal(signal.SIGTERM, lambda *_: (_ for _ in ()).throw(RuntimeError('Despliegue interrumpido.')))
        main()
    except (OSError, RuntimeError, sqlite3.Error, subprocess.CalledProcessError) as exc:
        print(f'[ERROR] {exc}', file=sys.stderr)
        sys.exit(1)

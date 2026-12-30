"""Stage only the build inputs. Blood requires a cache outside its workspace."""
from contextlib import contextmanager
import hashlib, os, re, shutil, stat, subprocess, sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
STOCK = '5e39bf1df33b6f948a10ad29dc8060682bf0233d'

def native_input(src, out, cache, relative):
    # With #pragma once in the include tree Blood keys on file IDs too.
    # Preserve the ID of an unchanged private copy, never link a real
    # source into a build. A deleted file is never requested here.
    saved = cache/hashlib.sha256(os.fsencode(relative)).hexdigest()
    if saved.is_symlink():
        raise SystemExit('linked native input: '+str(saved))
    if saved.exists():
        a, b = src.stat(), saved.stat()
        if (stat.S_ISREG(b.st_mode) and b.st_nlink == 1 and
                (a.st_mtime_ns, a.st_mode, a.st_size) == (b.st_mtime_ns, b.st_mode, b.st_size)
                and src.read_bytes() == saved.read_bytes()):
            os.link(saved, out)
            return
        saved.unlink()
    shutil.copy2(src, out)
    os.link(out, saved)


def snapshot(root, dest, fingers=False, revision=None):
    native = root/'.tmp/native-0.0.26'
    if native.resolve()!=native: raise SystemExit('linked native cache')
    native.mkdir(mode=0o700, exist_ok=True)
    lock = (root/'package.lock').read_text()
    if set(re.findall(r'commit: "([^"]+)"', lock)) != {STOCK}:
        raise SystemExit('expected the Blood 0.0.26 lock')
    if revision:
        paths = dict(re.findall(r'LockedDep [{]\s+name: "([^"]+)"[^}]*?path: "(pkg/[^"]+)"', lock))
        def pin(m):
            return m[1]+'.Git { url: "https://github.com/anomalyco/blood.git", rev: "'+revision+'", path: "'+paths[m[2]]+'" }'
    else:
        (dest/'package.lock').write_text(lock)
    for d, dirs, names in os.walk(root):
        dirs[:] = [n for n in dirs if not n.startswith('.') and n not in ('out','dist','shots','__pycache__')]
        for name in names:
            if not name.endswith(('.blood','.c','.m','.h','.inc','.mm','.cpp','.hpp')): continue
            src = Path(d)/name
            if src.is_symlink(): raise SystemExit('linked source: '+str(src))
            out = dest/src.relative_to(root)
            out.parent.mkdir(parents=True,exist_ok=True)
            if revision and name == 'package.blood':
                text = re.sub(r'(Dep\s*\{\s*name:\s*"([^"]+)"\s*,\s*source:\s*)\.Blood\b',pin,src.read_text())
                out.write_text(text)
            elif name == 'workspace.blood' and fingers:
                text = src.read_text()
                if '"test/finger_scroll"' not in text:
                    text = text.replace('members: [','members: ["test/finger_scroll", ',1)
                out.write_text(text)
            elif not name.endswith('.blood'):
                native_input(src, out, native, src.relative_to(root))
            else: shutil.copy2(src,out)


def daemon_fixtures(root, dest):
    """The test process runs in dest, including when it opens relative paths."""
    golden = root/'daemon/codex/golden.json'
    if golden.is_symlink() or not golden.is_file():
        raise SystemExit('Not run: missing recorded Codex fixture '+str(golden))
    shutil.copyfile(golden, dest/'daemon/codex/golden.json')
    target = dest/'.tmp/fakes/fake-codex'
    target.parent.mkdir(parents=True, exist_ok=True)
    for fake in (root/'.tmp/fakes/fake-codex', root.parent/'reference-bins/fake-codex'):
        if fake.is_file() and not fake.is_symlink() and os.access(fake, os.X_OK):
            shutil.copy2(fake, target)
            return
    # Blood reports unavailable cases separately, with the reason.
    tests = dest/'daemon/codex/fake_codex_tests.blood'
    reason = 'missing executable .tmp/fakes/fake-codex or reference-bins/fake-codex'
    tests.write_text(re.sub(r'^test "fake-codex:', '@skip("'+reason+'")\ntest "fake-codex:', tests.read_text(), flags=re.M))
    print('Codex stand-in tests unavailable: '+reason, file=sys.stderr)


def arguments(words):
    # The compiler runs inside the generated workspace. Publish outputs and
    # keep the store where callers and the cleaner expect them. Leave run args alone.
    args = list(words)
    end = args.index('--') if '--' in args else len(args)
    paths = ('-o','--db','--emit-header','--self-profile-trace')
    for i in range(1,end):
        opt, eq, value = args[i].partition('=')
        if opt in paths and eq and value and value!='-':
            args[i] = opt+'='+str(ROOT/value)
        elif args[i-1] in paths and args[i]!='-':
            args[i] = str(ROOT/args[i])
    if not any(a.split('=')[0] in ('--slot','--db') for a in args[:end]):
        slot = None
        if args[0]=='check' and end>1 and (ROOT/args[1]/'package.blood').is_file():
            slot = 'check-'+args[1].strip('/').replace('/','-')
        if args[0]=='build': slot = 'build'
        if slot: args[end:end] = ['--slot',slot]
    return args

@contextmanager
def workspace(root):
    # Both wrapper locks are inherited by the compiler. Keep a stable
    # physical path for v1/ws, but never compile stale files from a crash.
    tmp = root/'.tmp'
    if tmp.resolve()!=tmp: raise SystemExit('linked staging directory')
    dest = tmp/'blood-0.0.26'
    # Origin records identify the workspace by inode and birth time too.
    # Preserve the directory, discarding only the generated contents.
    def clear():
        for path in dest.iterdir():
            if path.name=='.generated': continue
            if path.is_symlink() or not path.is_dir(): path.unlink()
            else: shutil.rmtree(path)
    if dest.exists():
        if dest.is_symlink() or (dest/'.generated').is_symlink() or not (dest/'.generated').is_file():
            raise SystemExit('unexpected workspace at '+str(dest))
        clear()
    else:
        dest.mkdir(mode=0o700)
        (dest/'.generated').touch()
    # Blood looks upward for .git and refuses a cache inside that checkout.
    # In a clone it would find the clone's, which holds .home. This folder is
    # generated and its own root. Empty, so git itself passes over it.
    (dest/'.git').mkdir()
    try:
        yield dest
    finally:
        clear()

def launch(args):
    if not args: raise SystemExit('specify a Blood command')
    if args[0]=='pkg' and (not args[1:] or args[1] in ('add','remove','update') and '--dry-run' not in args):
        raise SystemExit('package edits cannot be made in a build snapshot')
    if '--apply' in args or ('--update' in args and args[0]=='test'):
        raise SystemExit('cannot update source files from a build snapshot')
    with workspace(ROOT) as dest:
        snapshot(ROOT,dest,args[0]=='test' and any(a in ('test/finger_scroll','finger_scroll') for a in args))
        if args[0]=='test' and (dest/'daemon/codex/fake_codex_tests.blood').exists():
            daemon_fixtures(ROOT,dest)
        env=dict(os.environ,BB_INNER='stock')
        cmd=[ROOT/'sandboxed-blood']
        def execute(words):
            return subprocess.call(cmd+arguments(words),cwd=dest,env=env,pass_fds=(7,8))
        if sys.platform.startswith('linux') and args in (['test','daemon'], ['test','daemon/']):
            for part in ('chats','core','codex','accounts','machine','base','bots','tools'):
                rc=execute(['test','daemon/'+part+'/'])
                if rc: return rc
        implicit = args[0]=='build' and not any(a.split('=')[0]=='-o' for a in args)
        before = set(dest.iterdir()) if implicit else set()
        rc=execute(args)
        if rc: return rc
        if args[:2]==['pkg','lock'] and (dest/'package.lock').read_bytes()!=(ROOT/'package.lock').read_bytes():
            raise SystemExit('changed lock needs a separate authority review')
        if implicit:
            for out in set(dest.iterdir()) - before:
                if out.is_file() and not out.is_symlink():
                    try: os.link(out,ROOT/out.name)
                    except FileExistsError: raise SystemExit('Output exists. Use -o OUT to replace it.')
        return 0

if __name__ == '__main__': sys.exit(launch(sys.argv[1:]))

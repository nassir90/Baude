#!/usr/bin/env python3
"""Removes the git worktrees of Baude whose work is on main, with their build output. Says what it would do; does it
with --go. Never forces. Usage: clean_worktrees.py [CHECKOUT] [--go]    (CHECKOUT: ~/projects/Baude if none)

A worktree goes only if a PR was merged with this very commit as its head, nothing in it is modified or untracked, what
git ignores there is only build output, it isn't locked, its own log holds no commit that nothing else keeps, no process
and no chat that isn't archived works in it, and it has been left alone for a day (a chat elsewhere may work in it by its
path). If any of that can't be found out, nothing is removed."""
import json,os,re,subprocess,sys,time
R=os.path.expanduser(sys.argv[1] if len(sys.argv)>1 and not sys.argv[1].startswith('-') else '~/projects/Baude'); GO='--go' in sys.argv
def run(*a,cwd=R):
    p=subprocess.run(a,cwd=cwd,capture_output=True,text=True); return p.returncode,p.stdout.strip()
# (by their whole path: a folder of the same name elsewhere may be someone's work)
BUILD=re.compile(r'(rust/target|rust/dist|rust/web/dist|site/public|site/\.cloudflare|android/(app/)?build|android/\.gradle|apple-claude/\.build|tests/parity/out|([^/]+/)*(node_modules|__pycache__))/|([^/]+/)*(\.DS_Store|[^/]+\.pyc)')
def only_here(git_dir,head):
    """Commits in this worktree's own log (which goes with it) that no branch, tag, or branch's log keeps: reset or made
    detached there, and nowhere else."""
    log=os.path.join(git_dir,'logs/HEAD')
    if not os.path.exists(log): return []
    seen={c for l in open(log,errors='replace') for c in l.split()[:2]}-{'0'*40,head}
    kept=set()
    for d,_,fs in os.walk(os.path.join(COMMON,'logs/refs')):
        for f in fs: kept|={l.split()[1] for l in open(os.path.join(d,f),errors='replace') if l.strip()}
    seen=sorted(seen-kept)
    if not seen: return []
    code,out=run('git','rev-list','--ignore-missing','--no-walk',*seen)
    if code: return ['unknown']
    there=out.split()
    if not there: return []
    code,out=run('git','rev-list',*there,'--not',head,'--branches','--tags','--remotes')
    return out.split() if not code else ['unknown']
COMMON=run('git','rev-parse','--path-format=absolute','--git-common-dir')[1]
code,out=run('gh','pr','list','-R','nassir90/Baude','--state','merged','--limit','1500','--json','headRefOid')
if code: sys.exit('could not read the merged PRs: nothing done')
heads={p['headRefOid'] for p in json.loads(out)}
code,cw=run('lsof','-a','-d','cwd','-Fn'); cwds=[l[1:] for l in cw.splitlines() if l.startswith('n/')]
if not cwds: sys.exit('could not list running processes: nothing done')
# (a chat that's idle has no process, and still needs its folder)
S=os.path.expanduser('~/.local/share/baude/server/sessions'); chats=[]
for f in os.listdir(S):
    try: c=json.load(open(os.path.join(S,f)))
    except (ValueError,OSError): sys.exit(f'could not read chat {f}: nothing done')
    if not c.get('archived') and c.get('cwd'): chats.append(os.path.realpath(c['cwd']))
if not chats: sys.exit('found no chats: nothing done')
total=0
for block in run('git','worktree','list','--porcelain')[1].split('\n\n')[1:]:
    d=dict((l.split(' ',1)+[''])[:2] for l in block.splitlines()); w=d['worktree']; head=d.get('HEAD','')
    if not os.path.isdir(w): continue
    why=None
    if 'locked' in d: why='locked'
    elif any(c==w or c.startswith(w+'/') for c in cwds): why='a process is in it'
    elif any(c==os.path.realpath(w) or c.startswith(os.path.realpath(w)+'/') for c in chats): why='a chat works in it'
    elif head not in heads: why='no merged PR ends in this commit'
    else:
        st=run('git','status','--porcelain','--ignored',cwd=w)[1].splitlines()
        dirty=[l for l in st if not l.startswith('!!')]; other=[l[3:] for l in st if l.startswith('!!') and not BUILD.fullmatch(l[3:].strip('"'))]
        gd=run('git','rev-parse','--absolute-git-dir',cwd=w)[1]
        idx=max([os.path.getmtime(p) for p in (w,gd+'/HEAD',gd+'/index',gd+'/logs/HEAD',w+'/rust/target') if os.path.exists(p)])
        if dirty: why=f'{len(dirty)} uncommitted'
        elif other: why='other ignored files: '+', '.join(other[:3])
        elif time.time()-idx<86400: why='used in the last day'
        elif lost:=only_here(gd,head): why=f'{len(lost)} commits only its own log keeps'
    kb=int((run('du','-sk',w)[1].split() or ['0'])[0]) if not why else 0
    if why: print(f'keep    {os.path.basename(w)}: {why}'); continue
    total+=kb; print(f'{"remove" if GO else "would remove"}  {os.path.basename(w)}  {kb/1e6:.1f} GB  {d.get("branch","detached").replace("refs/heads/","")}')
    if GO:
        # (no --force: git itself refuses if anything uncommitted turned up since)
        p=subprocess.run(['git','worktree','remove',w],cwd=R,capture_output=True,text=True)
        if p.returncode: print('   git refused:',p.stderr.strip()[:200])
print(f'{total/1e6:.1f} GB')

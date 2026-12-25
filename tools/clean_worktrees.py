#!/usr/bin/env python3
"""Removes the git worktrees of Baude whose work is on main, with their build output. Says what it would do; does it
with --go. Never forces. Usage: clean_worktrees.py [CHECKOUT] [--go]    (CHECKOUT: ~/projects/Baude if none)

A worktree goes only if its PR is merged with this very commit as its head (or the commit is in main), nothing in it is
modified or untracked, what git ignores there is only build output, it isn't locked, no process and no chat that isn't
archived works in it, and it has been left alone for an hour. If any of that can't be found out, nothing is removed."""
import json,os,re,subprocess,sys,time
R=os.path.expanduser(sys.argv[1] if len(sys.argv)>1 and not sys.argv[1].startswith('-') else '~/projects/Baude'); GO='--go' in sys.argv
def run(*a,cwd=R):
    p=subprocess.run(a,cwd=cwd,capture_output=True,text=True); return p.returncode,p.stdout.strip()
BUILD=re.compile(r'(^|/)(target|node_modules|build|\.gradle|\.kotlin|dist|__pycache__|\.wrangler|\.vite)/$|(^|/)\.DS_Store$|\.pyc$')
code,out=run('gh','pr','list','-R','nassir90/Baude','--state','merged','--limit','1500','--json','number,headRefName,headRefOid')
if code: sys.exit('could not read the merged PRs: nothing done')
merged={(p['headRefName'],p['headRefOid']):p['number'] for p in json.loads(out)}; heads={o for _,o in merged}
code,_=run('git','fetch','-q','origin','main')
if code: sys.exit('could not fetch main: nothing done')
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
    elif head not in heads and run('git','merge-base','--is-ancestor',head,'origin/main')[0]: why='not merged'
    else:
        st=run('git','status','--porcelain','--ignored',cwd=w)[1].splitlines()
        dirty=[l for l in st if not l.startswith('!!')]; other=[l[3:] for l in st if l.startswith('!!') and not BUILD.search(l[3:])]
        gd=run('git','rev-parse','--absolute-git-dir',cwd=w)[1]
        idx=max([os.path.getmtime(p) for p in (w,gd+'/HEAD',gd+'/index',gd+'/logs/HEAD',w+'/rust/target') if os.path.exists(p)])
        if dirty: why=f'{len(dirty)} uncommitted'
        elif other: why='other ignored files: '+', '.join(other[:3])
        elif time.time()-idx<3600: why='used in the last hour'
    kb=int((run('du','-sk',w)[1].split() or ['0'])[0]) if not why else 0
    if why: print(f'keep    {os.path.basename(w)}: {why}'); continue
    total+=kb; print(f'{"remove" if GO else "would remove"}  {os.path.basename(w)}  {kb/1e6:.1f} GB  {d.get("branch","detached").replace("refs/heads/","")}')
    if GO:
        # (no --force: git itself refuses if anything uncommitted turned up since)
        p=subprocess.run(['git','worktree','remove',w],cwd=R,capture_output=True,text=True)
        if p.returncode: print('   git refused:',p.stderr.strip()[:200])
print(f'{total/1e6:.1f} GB')

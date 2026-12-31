import hashlib,json,os,subprocess,sys,tempfile
q=json.load(sys.stdin)
c=q['config'];i=q['inputs']
def done(outcome='ok',**data):
    print(json.dumps(dict(version=1,identity=q['identity'],outcome=outcome,data=data,artifacts={})))
def tail(t):
    return t[-6000:]
def story():
    s=i['story']
    lines=['Story '+str(s.get('id',''))+': '+str(s.get('title',''))]
    if s.get('problem'): lines+=['','Problem:',str(s['problem'])]
    if s.get('criteria'): lines+=['','Acceptance criteria:']+['- '+str(x) for x in s['criteria']]
    return '\n'.join(lines)
def agent(prompt):
    r=subprocess.run(c['command'],input=prompt,capture_output=True,text=True)
    sys.stderr.write(tail(r.stderr))
    if r.returncode: sys.exit(r.returncode)
    return r.stdout
def git(*a):
    return subprocess.run(['git',*a],capture_output=True,text=True)
def snapshot():
    # Every path git reports as changed or untracked, with its content digest.
    out=subprocess.run(['git','--no-optional-locks','status','--porcelain=v1','-z','-uall','--no-renames'],capture_output=True,check=True).stdout
    state={}
    for e in out.decode('utf-8','surrogateescape').split('\0'):
        if len(e)<4: continue
        try:
            with open(e[3:],'rb') as f: h=hashlib.sha256(f.read()).hexdigest()
        except OSError: h='missing'
        state[e[3:]]=e[:2]+h
    return state
def checked_git(*args, cwd=None, env=None):
    r=subprocess.run(['git',*args],cwd=cwd,env=env,capture_output=True,text=True)
    if r.returncode: raise RuntimeError(tail(r.stderr or r.stdout))
    return r.stdout.strip()
def head_ref():
    r=git('symbolic-ref','-q','HEAD')
    if r.returncode not in (0,1): raise RuntimeError(tail(r.stderr))
    return r.stdout.strip() or 'HEAD'
def candidate_tree(paths, base, index):
    env={**os.environ,'GIT_INDEX_FILE':index,'GIT_LITERAL_PATHSPECS':'1'}
    checked_git('read-tree',base,env=env)
    if paths: checked_git('add','-A','--',*paths,env=env)
    return checked_git('write-tree',env=env)
def in_scope(x):
    return any(x==p or x.startswith(p.rstrip('/')+'/') for p in i['story'].get('file_scope') or [])
s=i['story'];changed=i['changed'];reviewed=i['reviewed']
def refuse(why):
    sys.stderr.write(why); done('refused',commit='',diagnostic=why); sys.exit(0)
candidate=i['candidate']
if not candidate.get('base') or not candidate.get('tree') or not candidate.get('commit') or not candidate.get('ref'):
    refuse('verification did not produce a deliverable candidate')
# Only paths an attempt changed; files that were there before the run stay out.
head=checked_git('rev-parse','HEAD')
recovering=head==candidate['commit']
current=snapshot()
moved=sorted(x for x in changed if not recovering and current.get(x)!=reviewed.get(x))
if moved: refuse('changed after the review: '+', '.join(moved))
foreign=sorted(x for x in git('diff','--cached','--name-only','-z').stdout.split('\0') if x and x not in changed)
if foreign: refuse('staged paths outside this run: '+', '.join(foreign))
paths=changed if recovering else [x for x in changed if x in current]
try:
    base=candidate['base']
    if head not in (base,candidate['commit']): refuse('HEAD changed after verification')
    if head_ref()!=candidate['ref']: refuse('target branch changed after verification')
    with tempfile.TemporaryDirectory(prefix='tuic-delivery-') as tmp:
        if candidate_tree(paths,base,os.path.join(tmp,'index'))!=candidate.get('tree'):
            refuse('delivery candidate differs from the verified tree')
except (RuntimeError,OSError) as error:
    refuse('could not check the verified tree: '+str(error))
try:
    if checked_git('rev-parse',base+'^{tree}')==candidate['tree']: refuse('nothing to deliver')
    if any(os.path.exists(checked_git('rev-parse','--git-path',name))
           for name in ('MERGE_HEAD','CHERRY_PICK_HEAD','REVERT_HEAD','rebase-merge','rebase-apply','sequencer')):
        refuse('another Git operation is in progress')
    commit=candidate['commit']
    if checked_git('rev-list','--parents','-n','1',commit).split()!=[commit,base]:
        refuse('prepared commit has a different parent')
    if checked_git('rev-parse',commit+'^{tree}')!=candidate['tree']:
        refuse('prepared commit has a different tree')
    # Publication uses the already tested, hooked and reviewed commit exactly once.
    if not recovering:
        subject=checked_git('show','-s','--format=%s',commit)
        checked_git('update-ref','-m','commit: '+subject,candidate['ref'],commit,base)
except (RuntimeError,OSError) as error:
    refuse('could not publish verified tree: '+str(error))
# Align the real index with the new commit without writing working tree files.
index=git('read-tree','HEAD')
if index.returncode:
    sys.stderr.write('Commit published; could not refresh index: '+tail(index.stderr))
done(commit=commit,diagnostic=tail(index.stderr) if index.returncode else '')

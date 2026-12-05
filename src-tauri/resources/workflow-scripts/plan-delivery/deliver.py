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
if not candidate.get('base') or not candidate.get('tree'):
    refuse('verification did not produce a deliverable candidate')
# Only paths an attempt changed; files that were there before the run stay out.
current=snapshot()
moved=sorted(x for x in changed if current.get(x)!=reviewed.get(x))
if moved: refuse('changed after the review: '+', '.join(moved))
foreign=sorted(x for x in git('diff','--cached','--name-only','-z').stdout.split('\0') if x and x not in changed)
if foreign: refuse('staged paths outside this run: '+', '.join(foreign))
paths=[x for x in changed if x in current]
try:
    base=checked_git('rev-parse','HEAD')
    if base!=candidate.get('base'): refuse('HEAD changed after verification')
    with tempfile.TemporaryDirectory(prefix='tuic-delivery-') as tmp:
        if candidate_tree(paths,base,os.path.join(tmp,'index'))!=candidate.get('tree'):
            refuse('delivery candidate differs from the verified tree')
except (RuntimeError,OSError) as error:
    refuse('could not check the verified tree: '+str(error))
try:
    hooks=checked_git('rev-parse','--git-path','hooks')
    # Do not silently bypass repository commit hooks. A manual commit is needed
    # when Git's normal commit sequence can replace the verified index.
    commit_hooks=[name for name in ('pre-commit','prepare-commit-msg','commit-msg','post-commit','post-rewrite')
                  if os.path.isfile(os.path.join(hooks,name))]
    if commit_hooks: refuse('automatic delivery cannot run repository commit hooks: '+', '.join(commit_hooks))
    if checked_git('rev-parse',base+'^{tree}')==candidate['tree']: refuse('nothing to deliver')
    if any(os.path.exists(checked_git('rev-parse','--git-path',name))
           for name in ('MERGE_HEAD','CHERRY_PICK_HEAD','REVERT_HEAD','rebase-merge','rebase-apply','sequencer')):
        refuse('another Git operation is in progress')
    # Keep the original index untouched on refusal. Only publish the verified
    # immutable tree, and require the verified parent to still be HEAD.
    message=str(s.get('title') or 'Story delivery')+' (#'+str(s['id'])+')'
    signing=git('config','--type=bool','--get','commit.gpgsign')
    if signing.returncode not in (0,1): refuse('could not read commit signing configuration')
    sign=['-S'] if signing.stdout.strip()=='true' else []
    commit=checked_git('commit-tree',candidate['tree'],'-p',base,*sign,'-m',message)
    checked_git('update-ref','-m','commit: '+message.splitlines()[0],'HEAD',commit,base)
except (RuntimeError,OSError) as error:
    refuse('could not publish verified tree: '+str(error))
# Align the real index with the new commit without writing working tree files.
index=git('read-tree','HEAD')
if index.returncode:
    sys.stderr.write('Commit published; could not refresh index: '+tail(index.stderr))
done(commit=commit,diagnostic=tail(index.stderr) if index.returncode else '')

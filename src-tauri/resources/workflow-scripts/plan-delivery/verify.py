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
def tracked_stats(checkout):
    names=checked_git('ls-files','-z',cwd=checkout).split('\0')
    stats={}
    for n in filter(None,names):
        try: s=os.lstat(os.path.join(checkout,n)); stats[n]=(s.st_ino,s.st_ctime_ns,s.st_mtime_ns,s.st_size,s.st_mode)
        except OSError: stats[n]=None
    return stats
try:
    with tempfile.TemporaryDirectory(prefix='tuic-delivery-') as tmp:
        base=checked_git('rev-parse','HEAD')
        current=snapshot()
        paths=[x for x in i['changed'] if x in current]
        tree=candidate_tree(paths,base,os.path.join(tmp,'index'))
        checkout=os.path.join(tmp,'candidate')
        checked_git('clone','--quiet','--shared','--no-checkout','--',os.getcwd(),checkout)
        checked_git('update-ref','--no-deref','HEAD',base,cwd=checkout)
        # Keep HEAD at the base so diff-based verification still sees the changes.
        checked_git('read-tree','--reset','-u',tree,cwd=checkout)
        before=tracked_stats(checkout)
        if c.get('verification_policy')=='opt_out':
            r=subprocess.CompletedProcess([],0,'Verification explicitly opted out','')
        elif c.get('verification_policy')=='command':
            r=subprocess.run(c['command'],cwd=checkout,stdin=subprocess.DEVNULL,capture_output=True,text=True)
        else:
            raise RuntimeError('explicit verification policy required')
        passed=r.returncode==0
        report=tail(r.stdout+r.stderr)
        if passed:
            # Any write to a tracked file changes its inode or ctime, even when restored before exit.
            after=tracked_stats(checkout)
            changed='\n'.join(sorted(p for p in before if before[p]!=after.get(p)))
            if changed:
                passed=False
                report='Verification modified tracked candidate files: '+tail(changed.replace('\n',', '))
        result=dict(passed=passed,report=report,candidate={'base':base,'tree':tree} if passed else {})
except (RuntimeError,OSError,subprocess.CalledProcessError) as error:
    result=dict(passed=False,report='Could not verify delivery candidate: '+str(error),candidate={})
done(**result)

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
v=i['verification'];paths=i['changed']
os.environ['GIT_LITERAL_PATHSPECS']='1'
# Review the immutable verified tree, including additions absent from git diff HEAD.
candidate=v.get('candidate',{})
try:
    base=candidate['base'];tree=candidate['tree']
    if checked_git('rev-parse','HEAD')!=base:
        raise RuntimeError('HEAD changed after verification')
    with tempfile.TemporaryDirectory(prefix='tuic-delivery-') as tmp:
        if candidate_tree(paths,base,os.path.join(tmp,'index'))!=tree:
            raise RuntimeError('candidate changed after verification')
    diff=checked_git('diff','--no-ext-diff','--no-textconv','--binary','--full-index',base,tree,'--')
    p=('Review the verified candidate against the story. This review runs before the delivery step, which alone publishes the prepared local commit. '
       'Assess implementation and verification criteria now; do not require a commit, push, or completed delivery at this stage. '
       'Do not edit files or commit. Reply APPROVE on the first line only when the candidate satisfies the implementation criteria; '
       'otherwise reply FIX on the first line, then the findings.\n\n'+story()
       +'\n\nVerification passed: True\n'+v['report']+'\n\nCandidate diff:\n'+diff)
    if len(p.encode('utf-8'))>262144:
        raise RuntimeError('complete review input exceeds 262144 bytes; narrow the candidate')
    if 'GIT binary patch' in diff:
        raise RuntimeError('binary candidate requires independent non-text review')
    state=snapshot()
    out=agent(p).strip()
    first=out.splitlines()[0].strip().upper() if out else ''
    done(approved=first=='APPROVE',findings=tail(out),reviewed={x:state.get(x) for x in paths})
except (KeyError,RuntimeError,OSError) as error:
    done(approved=False,findings='Could not review complete candidate: '+str(error),reviewed={})

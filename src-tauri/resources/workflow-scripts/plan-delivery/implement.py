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
p='Implement this story in the current repository. Edit files only; do not commit.\n\n'+story()
if i['findings']: p+='\n\nThe previous attempt was rejected. Correct these findings:\n'+json.dumps(i['findings'],indent=2)
before=snapshot()
out=agent(p)
after=snapshot()
new={x for x in set(before)|set(after) if before.get(x)!=after.get(x)}
# A new untracked path outside the story's file scope is a tool side effect
# (an index directory, a sandbox probe), not part of the story's change.
if i['story'].get('file_scope'):
    new={x for x in new if not (after.get(x) or before.get(x)).startswith('??') or in_scope(x)}
done(summary=tail(out),changed=sorted(set(i['changed'])|new))

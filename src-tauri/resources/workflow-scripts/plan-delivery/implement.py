import hashlib,json,os,stat,subprocess,sys,tempfile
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
    r=subprocess.run(c['command'],input=prompt,capture_output=True,text=True,errors='replace')
    sys.stderr.write(tail(r.stderr))
    if r.returncode: sys.exit(r.returncode)
    return r.stdout
def git(*a):
    return subprocess.run(['git',*a],capture_output=True,text=True)
def digest(path):
    # A link counts by its target text, as in Git. Only a regular file is opened:
    # a pipe or a device would block the step.
    h=hashlib.sha256()
    try:
        mode=os.lstat(path).st_mode
        if stat.S_ISLNK(mode): return 'link '+os.readlink(path)
        if not stat.S_ISREG(mode): return 'not a file'
        with open(path,'rb') as f:
            for block in iter(lambda:f.read(1<<20),b''): h.update(block)
    except OSError: return 'missing'
    return h.hexdigest()
def snapshot(root='.'):
    # Every path git reports as changed or untracked, with its content digest.
    out=subprocess.run(['git','--no-optional-locks','status','--porcelain=v1','-z','-uall','--no-renames'],cwd=root,capture_output=True,check=True).stdout
    return {e[3:]:e[:2]+digest(os.path.join(root,e[3:])) for e in out.decode('utf-8','surrogateescape').split('\0') if len(e)>3}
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
def project_folder():
    # The checkout of the user. A delivery works in a checkout of its own.
    folder=((q.get('subject') or {}).get('workspace') or {}).get('id')
    return folder if folder and os.path.isdir(folder) and not os.path.samefile(folder,'.') else None
def changed_content(root,before,after):
    # A file that the user staged or committed as it was did not change.
    return {x for x in set(before)|set(after)
            if x not in before or before[x][2:]!=digest(os.path.join(root,x))}
def stop_on_project_change(folder,paths):
    # The names come last: a notice keeps only the end of this text.
    names=sorted(paths)
    sys.stderr.write('\nThis delivery works only in '+os.getcwd()+'. TUIC did not undo anything and cannot tell who made the change.'
        +' Check these files before you start the story again with a new key.'
        +' Changed during this step in the project folder '+folder+': '+', '.join(names[:10])
        +(' and '+str(len(names)-10)+' more' if len(names)>10 else '')+'\n')
    sys.exit(1)
p='Implement this story in the current repository. Your working folder '+os.getcwd()+' is the checkout of this delivery and the only place where you can write. Do not change files in another checkout of this repository, also not where main is checked out. Edit files only; do not commit. The workflow commits, merges and delivers after you, and keeps uncommitted files of the user: if the story speaks about main, a merge, a delivery or such files, that part is for the workflow. Change only what the story asks. If a check fails for a reason outside the story, leave it red and name it in your summary.\n\n'+story()
if i['findings']: p+='\n\nThe previous attempt was rejected. Correct these findings, but not a failure from outside the story:\n'+json.dumps(i['findings'],indent=2)
folder=project_folder()
theirs=snapshot(folder) if folder else {}
before=snapshot()
out='';failure=None
try: out=agent(p)
except SystemExit as error: failure=error
after=snapshot()
new={x for x in set(before)|set(after) if before.get(x)!=after.get(x)}
# A new untracked path outside the story's file scope is a tool side effect
# (an index directory, a sandbox probe), not part of the story's change.
if i['story'].get('file_scope'):
    new={x for x in new if not (after.get(x) or before.get(x)).startswith('??') or in_scope(x)}
if folder:
    # The user can work there during a delivery. Only a file that this step also
    # concerns stops the run: in the story's scope, in the delivery's change, or
    # in the report of the agent. A delivery without any change has nothing to
    # deliver, so each changed file there can be its misplaced work.
    nothing=not new and not i['changed']
    moved={x for x in changed_content(folder,theirs,snapshot(folder)) if nothing or in_scope(x) or x in new or x in i['changed'] or x in out}
    if moved: stop_on_project_change(folder,moved)
if failure: raise failure
done(summary=tail(out),changed=sorted(set(i['changed'])|new))

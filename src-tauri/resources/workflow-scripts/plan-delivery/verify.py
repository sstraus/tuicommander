import hashlib,json,os,shlex,shutil,signal,subprocess,sys,tempfile,threading,time
started=time.monotonic()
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
def head_ref(checkout=None):
    r=subprocess.run(['git','symbolic-ref','-q','HEAD'],cwd=checkout,capture_output=True,text=True)
    if r.returncode not in (0,1): raise RuntimeError(tail(r.stderr))
    return r.stdout.strip() or 'HEAD'
def tracked_stats(checkout):
    names=checked_git('ls-files','-z',cwd=checkout).split('\0')
    stats={}
    for n in filter(None,names):
        try: s=os.lstat(os.path.join(checkout,n)); stats[n]=(s.st_ino,s.st_ctime_ns,s.st_mtime_ns,s.st_size,s.st_mode)
        except OSError: stats[n]=None
    return stats
# Git masks post-commit failures. Each proxy records the real hook result before
# returning it to Git, and invokes the real path so manager support files survive.
HOOK_RUNNER = r"""import errno,json,os,subprocess,sys
name,record,kind,command=sys.argv[1:5]
output=bytearray()
def save(code):
    with open(record+'.tmp','w') as f:
        json.dump({'hook':name,'exit':code,'output':output[-65536:].decode('utf-8','replace')},f)
    os.replace(record+'.tmp',record)
save(None)
try:
    argv=[command,*sys.argv[5:]] if kind=='file' else ['sh','-c',command+' "$@"',command,*sys.argv[5:]]
    try: p=subprocess.Popen(argv,stdout=subprocess.PIPE,stderr=subprocess.STDOUT)
    except OSError as error:
        if kind!='file' or error.errno!=errno.ENOEXEC: raise
        p=subprocess.Popen(['sh',*argv],stdout=subprocess.PIPE,stderr=subprocess.STDOUT)
    while True:
        chunk=p.stdout.read1(4096)
        if not chunk: break
        output.extend(chunk); del output[:-65536]; save(None)
    code=p.wait()
except OSError as error:
    code=127; output.extend(str(error).encode())
save(code)
sys.stdout.buffer.write(output[-65536:]); sys.exit(code)
"""
def bounded(argv, checkout, seconds):
    deadline=time.monotonic()+max(0.001,seconds)
    p=subprocess.Popen(argv,cwd=checkout,stdin=subprocess.DEVNULL,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,
                       start_new_session=os.name!='nt',
                       creationflags=subprocess.CREATE_NEW_PROCESS_GROUP if os.name=='nt' else 0)
    output=bytearray()
    def drain():
        while True:
            chunk=p.stdout.read1(4096)
            if not chunk: break
            output.extend(chunk); del output[:-65536]
    reader=threading.Thread(target=drain,daemon=True); reader.start()
    try:
        code=p.wait(timeout=max(0.001,seconds))
    except subprocess.TimeoutExpired:
        if os.name=='nt': subprocess.run(['taskkill','/PID',str(p.pid),'/T','/F'],capture_output=True)
        else: os.killpg(p.pid,signal.SIGKILL)
        p.wait(); reader.join(timeout=1)
        raise RuntimeError('Command exceeded its preparation deadline: '+output.decode('utf-8','replace')[-4000:])
    reader.join(timeout=max(0.001,deadline-time.monotonic()))
    if reader.is_alive():
        if os.name=='nt': subprocess.run(['taskkill','/PID',str(p.pid),'/T','/F'],capture_output=True)
        else:
            try: os.killpg(p.pid,signal.SIGKILL)
            except ProcessLookupError: pass
        reader.join(timeout=1)
        raise RuntimeError('Command descendants did not close their output')
    return code,output.decode('utf-8','replace')
def prepare(checkout,tmp,base,tree):
    ref=head_ref()
    if tree==checked_git('rev-parse',base+'^{tree}'):
        return {'base':base,'tree':tree,'commit':base,'ref':ref}
    if ref!='HEAD':
        checked_git('symbolic-ref','HEAD',ref,cwd=checkout)
        checked_git('update-ref',ref,base,cwd=checkout)
    for key in ('user.name','user.email','user.signingkey','commit.gpgsign','gpg.format',
                'gpg.program','gpg.ssh.program','gpg.ssh.defaultKeyCommand','gpg.x509.program'):
        setting=git('config','--get',key)
        if setting.returncode not in (0,1): raise RuntimeError('Could not read '+key)
        if setting.returncode==0: checked_git('config',key,setting.stdout.strip(),cwd=checkout)
    configured=git('config','--get','core.hooksPath')
    source=(os.path.join(tmp,'empty-hooks') if configured.returncode==0 and not configured.stdout.strip()
            else checked_git('rev-parse','--path-format=absolute','--git-path','hooks'))
    real=source
    common=checked_git('rev-parse','--path-format=absolute','--git-common-dir')
    for root,target in ((common,os.path.join(checkout,'.git')),(os.getcwd(),checkout)):
        try: relative=os.path.relpath(source,root)
        except ValueError: continue
        if relative!=os.pardir and not relative.startswith(os.pardir+os.sep):
            real=os.path.join(target,relative)
            if not os.path.exists(real) and os.path.isdir(source): shutil.copytree(source,real,symlinks=True)
            break
    local=git('config','--local','--includes','--null','--get-regexp',r'^hook\.')
    if local.returncode not in (0,1): raise RuntimeError('Could not read local hook configuration')
    for entry in filter(None,local.stdout.split('\0')):
        key,value=entry.split('\n',1)
        checked_git('config','--add',key,value,cwd=checkout)
    proxies=os.path.join(tmp,'hook-proxies'); os.makedirs(proxies)
    runner=os.path.join(tmp,'hook-runner.py')
    with open(runner,'w') as f: f.write(HOOK_RUNNER)
    records=[]
    def proxy(name,kind,command):
        record=os.path.join(tmp,'hook-'+str(len(records))+'.json'); records.append(record)
        return shlex.join([sys.executable,runner,name,record,kind,command])
    events=('pre-commit','prepare-commit-msg','commit-msg','post-commit')
    configured=git('config','--null','--get-regexp',r'^hook\..*\.command$')
    if configured.returncode not in (0,1): raise RuntimeError('Could not read configured hooks')
    commands=dict(entry.split('\n',1) for entry in filter(None,configured.stdout.split('\0')))
    for key,command in commands.items():
        name=key[5:-8]
        # Git lists disabled entries with a tab prefix; leave those disabled.
        active=[]
        for event in events:
            listed=subprocess.run(['git','hook','list',event],cwd=checkout,capture_output=True,text=True)
            if listed.returncode not in (0,1): raise RuntimeError(tail(listed.stderr))
            if name in listed.stdout.splitlines(): active.append(event)
        if active: checked_git('config','--replace-all',key,proxy('/'.join(active)+' ('+name+')','command',command),cwd=checkout)
    for name in events:
        hook=os.path.join(real,name)
        if not os.path.lexists(hook): continue
        if not os.path.isfile(hook): raise RuntimeError(name+' cannot start: '+hook)
        # Git ignores a hook file without the executable bit.
        if not os.access(hook,os.X_OK): continue
        with open(os.path.join(proxies,name),'w') as f:
            f.write('#!/bin/sh\nexec '+proxy(name,'file',hook)+' "$@"\n')
        os.chmod(os.path.join(proxies,name),0o755)
    checked_git('config','core.hooksPath',proxies,cwd=checkout)
    story=i['story']; message=str(story.get('title') or 'Story delivery')+' (#'+str(story['id'])+')'
    message_path=os.path.join(tmp,'message')
    with open(message_path,'w') as f: f.write(message+'\n')
    error=None
    try: code,output=bounded(['git','commit','-F',message_path],checkout,min(120,1800-5-(time.monotonic()-started)))
    except RuntimeError as caught: error=caught
    results=[]
    for record in records:
        if not os.path.exists(record): continue
        with open(record) as f: results.append(json.load(f))
    if error:
        raise RuntimeError(str(error)+'\n'+'\n'.join(r['hook']+': '+r['output'][-800:] for r in results))
    if any(r['exit'] is None or r['exit']<0 for r in results) or (code==0 and len(results)!=len(records)):
        sys.stderr.write('Uncertain commit hook result; stop the old processes and reconcile before retrying')
        sys.exit(1)
    failures=[r for r in results if r['exit']!=0]
    diagnostics='\n'.join(r['hook']+' exit '+str(r['exit'])+': '+r['output'][-800:] for r in results)
    # Compare both index and bytes; an unstaged formatter edit must fail too.
    commit=checked_git('rev-parse','HEAD',cwd=checkout)
    parents=checked_git('rev-list','--parents','-n','1',commit,cwd=checkout).split()
    stable=(parents==[commit,base] and checked_git('rev-parse','HEAD^{tree}',cwd=checkout)==tree
            and checked_git('write-tree',cwd=checkout)==tree
            and not checked_git('diff','--name-only',cwd=checkout)
            and head_ref(checkout)==ref)
    final_message=checked_git('show','-s','--format=%B',commit,cwd=checkout)
    if code or failures or not stable or message.strip() not in final_message:
        _,patch=bounded(['git','diff','--no-ext-diff','--no-textconv','--binary',tree,'--'],checkout,5)
        _,status=bounded(['git','status','--porcelain=v1','--untracked-files=normal'],checkout,5)
        raise RuntimeError('Commit hooks rejected candidate: '+diagnostics+"\nGit exit "+str(code)+
                           '\n'+output[-800:]+'\n'+status[-500:]+'\n'+patch[-1000:])
    # Fetch objects only: neither a source ref nor FETCH_HEAD is changed.
    checked_git('fetch','--no-write-fetch-head','--no-tags',checkout,commit)
    return {'base':base,'tree':tree,'commit':commit,'ref':ref}
try:
    with tempfile.TemporaryDirectory(prefix='tuic-delivery-') as tmp:
        base=checked_git('rev-parse','HEAD')
        current=snapshot()
        paths=[x for x in i['changed'] if x in current]
        tree=candidate_tree(paths,base,os.path.join(tmp,'index'))
        checkout=os.path.join(tmp,'candidate')
        checked_git('clone','--quiet','--shared','--no-checkout','--template=','--',os.getcwd(),checkout)
        checked_git('update-ref','--no-deref','HEAD',base,cwd=checkout)
        # Keep HEAD at the base so diff-based verification still sees the changes.
        checked_git('read-tree','--reset','-u',tree,cwd=checkout)
        before=tracked_stats(checkout)
        if c.get('verification_policy')=='opt_out':
            r=subprocess.CompletedProcess([],0,'Verification explicitly opted out','')
        elif c.get('verification_policy')=='command':
            code,output=bounded(c['command'],checkout,1800-120-5-(time.monotonic()-started))
            r=subprocess.CompletedProcess(c['command'],code,output,'')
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
        candidate=prepare(checkout,tmp,base,tree) if passed else {}
        result=dict(passed=passed,report=report,candidate=candidate)
except (RuntimeError,OSError,subprocess.CalledProcessError) as error:
    result=dict(passed=False,report='Could not verify delivery candidate: '+str(error)[:5900],candidate={})
done(**result)

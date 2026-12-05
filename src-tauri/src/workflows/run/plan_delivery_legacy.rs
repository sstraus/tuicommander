//! Frozen inline version-1 sources for legacy bare tuic-remote releases only.
//! Remove once headless releases and installers deliver the resource archive.

pub(super) fn source(name: &str) -> String {
    let body = match name {
        "implement" => IMPLEMENT,
        "verify" => VERIFY,
        "review" => REVIEW,
        "deliver" => DELIVER,
        _ => unreachable!("unknown built-in plan delivery operation"),
    };
    format!("{PRELUDE}{body}")
}

const PRELUDE: &str = r#"import hashlib,json,os,subprocess,sys,tempfile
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
"#;

const IMPLEMENT: &str = r#"p='Implement this story in the current repository. Edit files only; do not commit.\n\n'+story()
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
"#;

const VERIFY: &str = r#"def tracked_stats(checkout):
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
        r=subprocess.run(c['command'],cwd=checkout,stdin=subprocess.DEVNULL,capture_output=True,text=True)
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
"#;

const REVIEW: &str = r#"v=i['verification'];paths=i['changed']
os.environ['GIT_LITERAL_PATHSPECS']='1'
# Only this run's own change: the paths its attempts changed.
status=git('status','--porcelain','--',*paths).stdout if paths else ''
diff=git('diff','HEAD','--',*paths).stdout if paths else ''
p=('Review the uncommitted change against the story. Reply APPROVE on the first line only when it satisfies every criterion; otherwise reply FIX on the first line, then the findings.\n\n'+story()
  +'\n\nVerification passed: '+str(v['passed'])+'\n'+v['report']
  +'\n\nChanged files:\n'+status+'\nDiff:\n'+tail(diff))
state=snapshot()
out=agent(p).strip()
first=out.splitlines()[0].strip().upper() if out else ''
done(approved=first.startswith('APPROVE'),findings=tail(out),reviewed={x:state.get(x) for x in paths})
"#;

const DELIVER: &str = r#"s=i['story'];changed=i['changed'];reviewed=i['reviewed']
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
"#;

import json,os,subprocess,sys,time
q=json.load(sys.stdin)
target=q['config']['target_branch'];ref='refs/heads/'+target
candidate=q['inputs']['candidate'];retries=q['inputs']['retries']
def done(outcome,commit='',changed=(),diagnostic=''):
    sys.stderr.write(diagnostic)
    data=dict(commit=commit,changed=list(changed),diagnostic=diagnostic,retries=retries)
    print(json.dumps(dict(version=1,identity=q['identity'],outcome=outcome,data=data,artifacts={})))
    sys.exit(0)
def refuse(why):
    done('refused',diagnostic=why[:6000])
def git(*args,cwd=None):
    return subprocess.run(['git',*args],cwd=cwd,capture_output=True,text=True,env={**os.environ,'LC_ALL':'C'})
def checked(*args,cwd=None):
    r=git(*args,cwd=cwd)
    if r.returncode: raise RuntimeError((r.stderr or r.stdout).strip())
    return r.stdout.strip('\n')
def ancestor(old,new):
    return git('merge-base','--is-ancestor',old,new).returncode==0
def names(text):
    return [x for x in text.split('\0') if x]
def target_tip():
    # Only the exact name: a case-insensitive disk also resolves Main to main.
    for line in checked('for-each-ref','--format=%(objectname) %(refname)',ref).splitlines():
        commit,name=line.split(' ',1)
        if name==ref: return commit
    refuse('the local target branch '+target+' does not exist')
def status(*args):
    text=checked('--no-optional-locks','status','--porcelain=v1','-z','--no-renames',*args)
    return [x[3:] for x in names(text)]
def target_checkout():
    # The folder that has the target branch checked out; none when no folder has it.
    path=None
    for field in checked('worktree','list','--porcelain','-z').split('\0'):
        if field.startswith('worktree '): path=field[9:]
        elif field=='branch '+ref: return path
def not_staged(folder,tip,commit):
    # The files of the delivery whose staged content is not the delivered one.
    paths=lambda *args:set(names(checked('diff','--name-only','-z','--no-renames',*args,cwd=folder)))
    return paths(tip,commit)&paths('--cached',commit)
def fast_forward(tip,commit):
    # Git refuses anything but a fast-forward. It names the local files that the
    # merge would overwrite, and leaves every other local change as it is.
    for attempt in range(10):
        # The user can switch branches between two attempts.
        folder=target_checkout()
        if folder:
            before=not_staged(folder,tip,commit)
            moved=git('merge','--quiet','--ff-only','--no-squash','--no-autostash','--no-overwrite-ignore',commit,cwd=folder)
        else:
            moved=git('fetch','--quiet','--no-write-fetch-head','--no-tags','.',commit+':'+ref)
        # Another Git process can hold the index lock of the checkout for a moment.
        if moved.returncode==0 or 'index.lock' not in moved.stderr: break
        time.sleep(1)
    now=target_tip()
    if ancestor(commit,now): done('merged',commit=commit)
    if now!=tip: return now
    why='could not merge into '+target+(' in '+folder if folder else '')+': '+(moved.stderr or moved.stdout).strip()
    if folder:
        # Git writes the files before it moves the branch.
        staged=sorted(before-not_staged(folder,tip,commit))
        if staged: why+='. '+target+' did not move, but Git left the change of this delivery staged in that folder: '+', '.join(staged)
    refuse(why)
try:
    base,commit,branch=candidate['base'],candidate['commit'],candidate['ref']
    tip=target_tip()
    if checked('rev-parse','HEAD')!=commit or git('symbolic-ref','-q','HEAD').stdout.strip()!=branch:
        refuse('the delivery branch changed after the review')
    if ancestor(commit,tip): done('merged',commit=commit)
    # The reviewed commit is the exact next state of the target only on this base.
    if tip==base: tip=fast_forward(tip,commit)
    if not retries:
        refuse(target+' kept moving during the checks of this delivery; it is at '+tip
               +' and does not have this change. Start the story again with a new key')
    retries-=1
    # The target moved after the checks. Put the change on its new tip in this
    # checkout, uncommitted, so the same checks and review run on the combination.
    combined=git('merge-tree','--write-tree','--no-messages','--name-only','-z','--merge-base='+base,tip,commit)
    fields=names(combined.stdout)
    if combined.returncode==1:
        refuse('the delivery conflicts with '+target+' in '+', '.join(fields[1:])+'; '+target
               +' is unchanged. Start the story again with a new key')
    if combined.returncode: raise RuntimeError(combined.stderr.strip())
    tree=fields[0]
    if tree==checked('rev-parse',tip+'^{tree}'): refuse(target+' already contains this change')
    changed=names(checked('diff','--name-only','-z','--no-renames',tip,tree))
    git('update-index','-q','--refresh')
    checked('read-tree','-m','-u',commit,tree)
    checked('update-ref','-m','delivery: move to '+target,branch,tip,commit)
    checked('read-tree',tip)
    hidden=sorted(set(changed)-set(status('-uall')))
    if hidden: refuse(target+' now ignores files of this delivery: '+', '.join(hidden))
    done('moved',changed=changed,diagnostic=target+' moved to '+tip+'; the combined change is checked again')
except (KeyError,OSError,RuntimeError,UnicodeError) as error:
    refuse('could not merge into '+target+': '+str(error))

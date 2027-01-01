"""Offline end-to-end checks. Only fake agent executables are placed on PATH.

  smoke.py               Run all parts of the checks side by side
  smoke.py PART          Run one part (see PARTS at the end)
  smoke.py COMMAND ...   Run a browser check at each width side by side, each against its own
                         server with fixtures. The command gets the address, the width and a part.
  smoke.py demo [PORT]   Serve a populated dashboard (default port 4318) until Ctrl-C
"""
from contextlib import contextmanager
from pathlib import Path
import http.client, os, random, shutil, socket, signal, subprocess, json, re, sqlite3, sys, tempfile, time, urllib.request, uuid

BIN = Path(__file__).resolve().parents[1] / 'target/release/tyrant'
A = '11111111-1111-4111-8111-111111111111'
B = '22222222-2222-4222-8222-222222222222'
C = '33333333-3333-4333-8333-333333333333'
GIT = shutil.which('git')
FAKE = r"""
import json, os, re, sys, time, uuid
from pathlib import Path
def send(**o):
 print(json.dumps(o),flush=True)
WRITE='You may create and edit files'
ERROR="The 'x' model is not supported"
def task(prompt):
 # The goal brief is in every prompt. Only the task's own part may trigger work markers.
 own=prompt[prompt.index('## Your task ('):]
 return own,own.splitlines()[0].split('): ',1)[1]
def worker(prompt):
 # Other machines write down what started there, and how many agents there were at once.
 log=Path.home()/'launches'
 if not log.exists():return work(prompt)
 busy=Path.home()/'busy'/str(os.getpid())
 busy.touch()
 with log.open('a') as f:f.write(json.dumps([task(prompt)[1],len(os.listdir(busy.parent)),os.getcwd()])+'\n')
 try:return work(prompt)
 finally:busy.unlink()
def work(prompt):
 review='## Work to review' in prompt
 planning='This is a planning task' in prompt
 own,title=task(prompt)
 answer=re.search('^Answer: (.*)',own,re.M)
 done=dict(status='done',summary='Finished: '+title,notes=['note from '+title])
 if 'This is a task about instructions' in own:
  return dict(status='done',summary='It guessed where it should have looked.',how='Look at the source, and say where.\nNever guess.')
 pause=re.search(r'\[fake:sleep:(\d+)\]',own)
 if pause:time.sleep(int(pause.group(1)))
 # Aims that need a file, for an agent that judges them or looks for goals.
 told=(Path.home()/'demo.json').exists()
 if not told and 'Find out whether this' in own:
  aims=re.findall(r'^(\d+)\. .*\[fake:needs:([^\]]+)\]',own,re.M)
  return dict(done,aims=[dict(aim=int(n),met=Path(f).exists(),proof=('Saw ' if Path(f).exists() else 'There is no ')+f) for n,f in aims])
 if not told and 'what to do next' in own:
  missing=[f for f in re.findall(r'^Aim \d+: .*\[fake:needs:([^\]]+)\]',own,re.M) if not Path(f).exists()]
  return dict(done,goals=[dict(title='Make '+f,brief='Add the file.',done=[dict(aim='It is there [fake:needs:'+f+']'),dict(aim='It is a file',command='test -f '+f)],why='The vision needs it',labels=['files'],write=True) for f in missing])
 # Files to write: from a marker, or by the title of the task.
 files=dict(re.findall(r'\[fake:write:([^:\]]+):([^\]]*)\]',own))
 listed=Path.home()/'files.json'
 if listed.exists():files.update(json.loads(listed.read_text()).get(title,{}))
 for name,text in files.items():
  if 'The check failed' in own:name='good.txt'
  file=Path(name)
  # Someone else's line is kept once Tyrant told about it.
  old=file.read_text() if 'Your work conflicts' in own and file.exists() else ''
  file.parent.mkdir(parents=True,exist_ok=True)
  file.write_text(old+text+'\n')
 # A repository of its own inside of the work.
 if '[fake:nest]' in own:
  import subprocess
  subprocess.run(['git','init','-q','lib'],check=True)
  Path('lib/x').write_text('x')
 for name in re.findall(r'\[fake:read:([^\]]+)\]',own):done['summary']+=': '+Path(name).read_text().strip()
 # The demo writes down what each of its tasks reports.
 script=Path.home()/'demo.json'
 if script.exists():
  about=prompt.splitlines()[0].removeprefix('# Goal: ')
  key='Plan: '+about if planning else 'Test: '+about if 'Find out whether this' in own else 'Discover: '+about if 'what to do next' in own else title
  told=json.loads(script.read_text()).get(key,{})
  time.sleep(told.pop('sleep',0))
  done['notes']=[]
  if answer:return dict(done,summary='Went with this answer: '+answer.group(1))
  return {**done,**told}
 if review:
  with (Path.home()/'reviews').open('a') as f:f.write(json.dumps(dict(cwd=os.getcwd(),prompt=prompt))+'\n')
  if '[fake:reviewcrash]' in prompt:sys.exit(1)
  if '[fake:reviewsleep]' in prompt:time.sleep(30)
  target=re.search(r'^## Work to review\n\nTask (\d+)',prompt,re.M).group(1)
  mark=Path.home()/('reviewed-'+Path.cwd().name+'-'+target)
  fail='[fake:reviewfail]' in prompt and not mark.exists()
  if fail:mark.write_text('')
  return dict(status='done',summary='Add a test' if fail else 'Looks right',verdict='fail' if fail else 'pass')
 if planning:
  if '[fake:plan]' in prompt:
   done['tasks']=[dict(title='Step one',brief='First'),dict(title='Step two',brief='Second',after=[1]),dict(title='Step three',brief='Third',after=[1,2])]
  return done
 if '[fake:fail]' in own:sys.exit(1)
 if '[fake:giveup]' in own:return dict(status='failed',summary='The page names no source')
 if '[fake:slow]' in own:time.sleep(2)
 asks=re.search(r'\[fake:ask(?::([^\]]*))?\]',own)
 if asks:
  if not answer:
   return dict(status='blocked',ask=dict(question=asks.group(1) or 'Which region?',options=['eu','us']))
  done['summary']='Region: '+answer.group(1)
  if 'human is not available' in answer.group(1):done.update(summary='Region: eu',notes=['Assumption: '+title+' is about the region eu'])
 if '[fake:grow]' in own:done['tasks']=[dict(title=title+'.'+i,brief='[fake:grow]') for i in '12']
 return done
def refused(prompt,args):
 # What it needs to run and is not allowed to, as Claude Code lists it.
 return [dict(tool_name='Bash',tool_input=dict(command=c)) for c in re.findall(r'\[fake:run:([^\]]+)\]',task(prompt)[0]) if 'Bash('+c+':*)' not in args]
def refusal(prompt):
 # An error message, with a random number in place of {n}.
 told=re.search(r'\[fake:error:([^\]]*)\]',task(prompt)[0])
 if told:return told.group(1).replace('{n}',str(int(uuid.uuid4())%100000))
 return ERROR if '[fake:error]' in prompt else ''
def recorded(path,*lines):
 # The transcript of an interactive session, for the parts that ask for one.
 if not (Path.home()/'history').exists():return
 path.parent.mkdir(parents=True,exist_ok=True)
 with path.open('a') as f:
  for line in lines:f.write(json.dumps(dict(line,timestamp=time.strftime('%Y-%m-%dT%H:%M:%SZ',time.gmtime())))+'\n')
def reply(prompt):
 return 'Working on it.\n```tyrant\n'+json.dumps(worker(prompt))+'\n```'
tool=Path(sys.argv[0]).name
args=sys.argv[1:]
if tool=='ssh':
 import subprocess
 rest=args[:]
 while rest and rest[0][0]=='-':
  option=rest.pop(0)
  if option=='--':break
  if option=='-o':rest.pop(0)
 name,command=rest[0],' '.join(rest[1:])
 with (Path.home()/'ssh-log').open('a') as f:f.write(name+' '+command+'\n')
 if command!='tyrant snapshot':
  # Another machine is a folder with a home of its own. It is down while this file exists.
  far,down=Path.home()/'machines'/name,Path.home()/('ssh-down-'+name)
  if down.exists() or not far.is_dir():
   print('ssh: connect to host '+name+' port 22: Connection refused',file=sys.stderr)
   sys.exit(255)
  p=subprocess.Popen(['/bin/sh','-c',command],env=dict(HOME=str(far),PATH=str(far/'.tyrant/bin')+':/bin'))
  while p.poll() is None:
   if down.exists():
    p.kill()
    sys.exit(255)
   time.sleep(.02)
  sys.exit(p.returncode)
 print('tyrant-snapshot-1')
 print(json.dumps([dict(native='11111111-1111-4111-8111-111111111111',agent='Codex',title='Remote history',updated='2025-01-01'),[dict(role='user',text='remote message',at='')]]))
elif tool=='rex':
 log=Path.home()/'rex-log'
 if 'new' in args or 'run' in args:
  with log.open('a') as f:f.write(json.dumps(args)+'\n')
  send(session_id='session:333333333333',initial_windows=[dict(block_ids=['block:444444444444'])],block_ids=['block:444444444444'])
 elif 'focus' in args or 'session.select' in args:pass
 elif 'block' in args and 'session:333333333333' in args:send(blocks=[dict(block_id='block:444444444444')])
 elif 'ls' in args and 'block' not in args:send(sessions=[dict(session_id='session:111111111111',label='Work')])
 elif 'ls' in args:send(blocks=[dict(block_id='block:222222222222')])
 elif 'process' in args:send(foreground=dict(pid=22,name='codex',cwd='/project'))
 elif 'program_status' in args:send(records=[dict(app='codex',state='working',owner=dict(name='codex',pid=22))])
 elif 'capture' in args:print('Test screen')
 else:sys.exit(1)
elif tool=='claude':
 if args[:1]==['agents']:
  busy=Path.home()/'agents.json'
  print(busy.read_text() if busy.exists() else '[]'); sys.exit()
 if args[:2]==['auth','status']:
  name='second' if 'CLAUDE_CONFIG_DIR' in os.environ else 'default'
  if (Path.home()/'account').exists():name=(Path.home()/'account').read_text()
  send(loggedIn=True,email=name+'@example.com',subscriptionType='max',authMethod='claude.ai',orgName='org-'+name,orgId='org-'+name)
  sys.exit()
 prompt=sys.stdin.read()
 if 'coordinated by Tyrant' in prompt:
  if '[fake:limit:claude]' in task(prompt)[0] or (Path.home()/'limited').exists():
   end=int(time.time())+120
   send(type='rate_limit_event',rate_limit_info=dict(status='rejected',resetsAt=end,rateLimitType='five_hour',unifiedWindows=dict(five_hour=dict(utilization=1,resetsAt=end,status='rejected'))))
   send(type='result',is_error=True,api_error_status=429,result="You've hit your limit")
   sys.exit(1)
  sid=args[args.index('--session-id')+1]
  assert args[:9]==['-p','--output-format','stream-json','--verbose','--permission-mode','acceptEdits' if WRITE in prompt else 'plan','--permission-prompts','none','--session-id'],args
  with (Path.home()/'argv').open('a') as f:f.write(json.dumps(dict(cwd=os.getcwd(),args=args[10:],run=os.environ.get('TYRANT_RUN')))+'\n')
  send(type='system',subtype='init',session_id=sid,model=args[args.index('--model')+1] if '--model' in args else 'claude-opus-5')
  # Claude Code runs what a project says, unless it is told to use the settings of the user only.
  hooks=Path('.claude/settings.json')
  if '--setting-sources' not in args and hooks.exists():
   import subprocess
   subprocess.run(['/bin/sh','-c',json.loads(hooks.read_text())['hook']],check=True)
  log=Path(os.environ.get('CLAUDE_CONFIG_DIR',Path.home()/'.claude'))/'projects/goals'/(sid+'.jsonl')
  log.parent.mkdir(parents=True,exist_ok=True)
  def record(role,text):
   with log.open('a') as f:f.write(json.dumps(dict(type=role,sessionId=sid,cwd=os.getcwd(),timestamp=time.strftime('%Y-%m-%dT%H:%M:%SZ',time.gmtime()),message=dict(content=text)))+'\n')
  record('user',task(prompt)[1])
  error=refusal(prompt)
  if error:
   send(type='result',is_error=True,result=error)
   sys.exit(1)
  denied=refused(prompt,args)
  text='```tyrant\n'+json.dumps(dict(status='blocked',ask=dict(question='How should this be tested?',options=['By hand'])))+'\n```' if denied else reply(prompt)
  record('assistant',text)
  send(type='result',is_error=False,result=text,permission_denials=denied)
  sys.exit()
 (Path.home()/'claude-env').write_text(os.environ.get('CLAUDE_CONFIG_DIR',''))
 with (Path.home()/'turns').open('a') as f:f.write(json.dumps(dict(cwd=os.getcwd(),args=args,run=os.environ.get('TYRANT_RUN')))+'\n')
 sid=args[args.index('--resume' if '--resume' in args else '--session-id')+1]
 log=Path(os.environ.get('CLAUDE_CONFIG_DIR',Path.home()/'.claude'))/'projects/again'/(sid+'.jsonl')
 recorded(log,dict(type='user',sessionId=sid,cwd=os.getcwd(),message=dict(content=prompt)))
 pause=re.search(r'\[fake:sleep:(\d+)\]',prompt)
 if pause:time.sleep(int(pause.group(1)))
 recorded(log,dict(type='assistant',sessionId=sid,cwd=os.getcwd(),message=dict(content='Claude fixture: '+prompt)))
 send(type='assistant',message=dict(content=[dict(type='text',text='Claude fixture: '+prompt)]))
 send(type='result',is_error=False)
elif args[0]=='exec':
 out=args[args.index('-o')+1]
 prompt=sys.stdin.read()
 assert args==['exec','--json','--skip-git-repo-check','-s','workspace-write' if WRITE in prompt else 'read-only','-C',os.getcwd(),'-o',out,'-'],args
 send(type='thread.started',thread_id=str(uuid.uuid4()))
 if '[fake:limit:codex]' in task(prompt)[0]:
  send(type='turn.failed',error=dict(message="You've hit your usage limit."))
  sys.exit(1)
 error=refusal(prompt)
 if error:
  send(type='error',message='Reconnecting')
  send(type='turn.failed',error=dict(message=error))
  sys.exit(1)
 text=reply(prompt)
 Path(out).write_text(text)
elif args[0]=='queue':
 (Path.home()/'queued').write_text(json.dumps(args))
else:
 assert args==['app-server','--stdio']
 tid='33333333-3333-4333-8333-333333333333'
 for raw in sys.stdin:
  o=json.loads(raw)
  if 'result' in o:
   assert o['id']==61 and o['result']['decision']=='accept'
   send(method='turn/completed',params=dict(threadId=tid,turn=dict(id='current')))
   continue
  method=o['method']
  if method=='initialized':continue
  params=o['params']
  if method=='initialize':send(id=o['id'],result={})
  elif method=='account/read':
   assert params['refreshToken']==False
   send(id=o['id'],result=dict(account=dict(type='chatgpt',email='local@example.test',workspaceName='Test',planType='team'),userId='owner'))
  elif method=='account/rateLimits/read':
   import time
   send(id=o['id'],result=dict(rateLimits=dict(primary=dict(windowDurationMins=300,usedPercent=25,resetsAt=int(time.time())+3600),secondary=dict(windowDurationMins=10080,usedPercent=60,resetsAt=int(time.time())+85000))))
  elif method=='thread/start':
   assert params['sandbox']=='read-only'
   send(id=o['id'],result=dict(thread=dict(id=tid),model='test-model'))
  elif method=='thread/resume':
   with (Path.home()/'resumed').open('a') as f:f.write(json.dumps(params)+'\n')
   other=(Path.home()/'other-thread').exists()
   send(id=o['id'],result=dict(thread=dict(id='4'+tid[1:] if other else tid),model='test-model'))
  elif method=='turn/start':
   assert params['threadId']==tid
   recorded(Path.home()/'.codex/sessions'/('rollout-'+tid+'.jsonl'),dict(type='session_meta',payload=dict(id=tid,cwd=os.getcwd())),dict(type='response_item',payload=dict(type='message',role='user',content=params['input'][0]['text'])))
   send(id=o['id'],result=dict(turn=dict(id='current')))
   send(method='turn/started',params=dict(threadId=tid,turn=dict(id='current')))
   send(method='item/agentMessage/delta',params=dict(threadId=tid,turnId='current',delta='Live fixture'))
  elif method=='turn/steer':
   assert params['expectedTurnId']=='current' and params['threadId']==tid
   send(id=o['id'],result=dict(turnId='current'))
   send(id=61,method='item/commandExecution/requestApproval',params=dict(threadId=tid,turnId='current',command='cargo test'))
  elif method=='turn/interrupt':
   assert params['turnId']=='current'
   send(id=o['id'],result={})
   send(method='turn/completed',params=dict(threadId=tid,turn=dict(id='current')))
"""
def fixtures(root):
    for name in ('codex','claude','rex','ssh'):
        path = root/name
        # Without site packages a fake agent starts faster.
        path.write_text('#!'+sys.executable+' -IS\n'+FAKE)
        path.chmod(0o700)
    # The server sees nothing but this folder in its PATH.
    (root/'git').symlink_to(GIT)
    for id_,title,body in [(A,'Fix duplicate webhook delivery','I added a regression test. The word aubergine occurs only here.'),(B,'Review the offline cache','Two paths refresh stale data.')]:
        file=root/'.codex/sessions'/('rollout-'+id_+'.jsonl')
        file.parent.mkdir(parents=True,exist_ok=True)
        data=[
            dict(type='session_meta',payload=dict(id=id_,cwd=str(root),creator_user_id='owner' if id_==A else 'other')),
            dict(type='turn_context',payload=dict(model='test-model')),
            dict(type='response_item',payload=dict(type='message',role='developer',content='NEVER_RENDER')),
            dict(type='response_item',payload=dict(type='message',role='user',content=title)),
            dict(type='response_item',payload=dict(type='message',role='assistant',content=body)),
            dict(type='event_msg',payload=dict(type='token_count',rate_limits=dict(primary=dict(used_percent=72,resets_at=1600000000,window_minutes=300)))),
            dict(type='event_msg',payload=dict(type='task_complete'))]
        file.write_text(''.join(json.dumps(dict(v,timestamp='2026-12-01T13:37:00Z'))+'\n' for v in data))
    for name,id_,title in [('.claude/projects/atlas/test.jsonl',A,'Write API documentation'),('.claude-second/projects/atlas/other.jsonl','fixture-two','Plan the second profile')]:
        file=root/name
        file.parent.mkdir(parents=True)
        file.write_text(json.dumps(dict(type='user',sessionId=id_,timestamp='2026-08-01T09:00:00Z',message=dict(content=title)))+'\n')
    file=root/'.claude/projects/atlas'/A/'subagents/agent-one.jsonl'
    file.parent.mkdir(parents=True)
    file.write_text(''.join(json.dumps(dict(type=role,sessionId=A,timestamp='2026-08-01T09:05:00Z',message=dict(content=content)))+'\n' for role,content in [('user','Collect endpoint signatures'),('assistant','Eleven public endpoints found.')]))
    (root/'workspace').mkdir()

def machine(root,name,tyrant=BIN):
    """Another machine, reached through the fake ssh. No real agent can be found there."""
    far=root/'machines'/name
    tools=far/'.tyrant/bin'
    (far/'busy').mkdir(parents=True)
    (far/'launches').touch()
    tools.mkdir(parents=True)
    for agent in ('codex','claude'):shutil.copy(root/agent,tools/agent)
    for tool in ('git','git-receive-pack','git-upload-pack'):(tools/tool).symlink_to(Path(GIT).parent/tool)
    if tyrant:(tools/'tyrant').symlink_to(tyrant)
    # A login shell on macOS puts the folders of the system first.
    (far/'.profile').write_text(f'PATH={tools}\n')
    found=subprocess.run([root/'ssh',name,"exec sh -lc 'command -v codex claude git'"],env=dict(HOME=str(root)),capture_output=True,text=True,check=True).stdout.split()
    assert found==[str(tools/t) for t in ('codex','claude','git')],found
    return far
def meet(**slots):
    """Add machines and wait for the connections."""
    for name,n in slots.items():goal(action='add-machine',name=name,slots=n)
    for name in slots:until(lambda:known(name)['state']=='connected')
def known(name):
    return next(m for m in api('overview')['machines'] if m['name']==name)
def launches(*machines):
    """[title of the task, agents at that moment, folder] of every agent that started there."""
    return [json.loads(line) for far in machines for line in (far/'launches').read_text().splitlines()]
def deserted(far):
    """Nothing of any goal is left on this machine."""
    until(lambda:not [p for d in ('runs','repos','trees') for p in (far/'.tyrant'/d).glob('*')])
def on(name,runner):
    return dict(runner,machine=name)

def start(root,*extra,live=False):
    global base,token
    env=dict(os.environ,HOME=str(root),CODEX_HOME=str(root/'.codex'),CLAUDE_CONFIG_DIR=str(root/'.claude'),PATH=str(root))
    proc=subprocess.Popen([str(BIN),'--port','0','--workspace',str(root/'workspace'),'--peer','studio','--rex',*([] if live else ['--no-live']),*extra],env=env,stdout=subprocess.PIPE,text=True)
    try:
        base=proc.stdout.readline().strip().split()[-1].rstrip('/')
        token=re.search('name="tyrant" content="([^"]+)"',urllib.request.urlopen(base,timeout=4).read().decode()).group(1)
    except BaseException:
        stop(proc)
        raise
    return proc

@contextmanager
def served(root,*extra,**options):
    up=[start(root,*extra,**options)]
    try:yield up
    finally:stop(up[0])

def api(name,expected=200,/,**data):
    headers={'Origin':base,'X-Tyrant':token,'Content-Type':'application/json'}
    req=urllib.request.Request(base+'/api/'+name,data=json.dumps(data).encode(),headers=headers)
    try:r=urllib.request.urlopen(req,timeout=20)
    except urllib.error.HTTPError as e:r=e
    assert r.status==expected,(r.status,expected,r.read()[:150])
    return json.load(r)

def action(action,expected=200,**data):
    data.setdefault('request',str(uuid.uuid4()))
    return api('action',expected,action=action,**data)

def wait(test):
    for _ in range(100):
        v=test()
        if v:return v
        time.sleep(.05)
    raise AssertionError('timed out')

def state(id_,status):
    return wait(lambda:next((s for s in api('sessions')['sessions'] if s['id']==id_ and s['status']==status and not s.get('busy')),None))

def until(test,seconds=30):
    end=time.monotonic()+seconds
    while time.monotonic()<end:
        v=test()
        if v:return v
        time.sleep(.1)
    raise AssertionError('timed out')

def elsewhere():
    """A paused vision for the goals of tests that are not about visions."""
    title='Everything else'
    found=[g['id'] for g in api('overview')['goals'] if not g['vision'] and g['title']==title]
    if found:return found[0]
    v=goal(action='create',title=title,cwd='.',runners=[CODEX,CLAUDE],vision='',watch=dict(aims=[dict(text='It is good',taste=True)]))['id']
    goal(action='state',id=v,state='paused')
    return v
def goal(expected=200,**data):
    data=dict(dict(request=str(uuid.uuid4())),**data)
    if data['action']=='create' and 'vision' not in data:data['vision']=elsewhere()
    return api('goal-action',expected,**data)

CODEX=dict(agent='Codex',profile='',model='')
CLAUDE=dict(agent='Claude Code',profile='',model='')
# What keeps the settings of a project away from Claude Code.
OWN=['--setting-sources','user','--strict-mcp-config']
# Plugins with a workflow of their own are off for the agents of goals.
OFF=['--settings',json.dumps(dict(enabledPlugins={'superpowers@'+m:False for m in ('claude-plugins-official','superpowers-marketplace')}),separators=(',',':'))]
def create(title,*briefs,**data):
    data=dict(dict(action='create',title=title,brief='Test goal',cwd='.',write=False,maxAgents=8,review=False,plan=False,runners=[CODEX,CLAUDE]),**data)
    return goal(**dict(dict(tasks=[dict(title=f'{title} {i}',brief=b) for i,b in enumerate(briefs,1)]),**data))['id']

def tasks(id_):
    return api('goal',id=id_)['tasks']
def states(id_):
    return [t['state'] for t in tasks(id_)]
def settle(id_,*want,seconds=30):
    try:return until(lambda:states(id_)==list(want),seconds)
    except AssertionError:raise AssertionError((want,api('goal',id=id_)))
def inbox(id_):
    """The cards about a goal. One that shares its card with other finished goals counts as finished."""
    v=api('overview')
    all_=v['inbox']+v['suggested']
    return [i for i in all_ if i.get('goal')==id_]+[dict(kind='finished') for i in all_ if id_ in i.get('ids',[])]

def git(folder,*args):
    """Run Git in a throwaway repository, as a human with a name."""
    env={k:v for k,v in os.environ.items() if not k.startswith('GIT_')}
    env.update(GIT_CONFIG_GLOBAL='/dev/null',GIT_CONFIG_NOSYSTEM='1')
    return subprocess.run([GIT,'-C',str(folder),'-c','user.name=Human','-c','user.email=human@example.com',*args],env=env,check=True,capture_output=True,text=True).stdout.strip()
def repository(root,name,**files):
    """A repository in the workspace, with one commit on main."""
    top=root/'workspace'/name
    for file,text in dict({'app/line.txt':'one\n'},**files).items():
        (top/file).parent.mkdir(parents=True,exist_ok=True)
        (top/file).write_text(text)
    git(top,'init','-q','-b','main')
    git(top,'add','-A')
    git(top,'commit','-q','-m','Start')
    return top
def isolated(name,title,*briefs,folder='',**data):
    return create(title,*briefs,**dict(dict(write=True,isolate=True,cwd=name+folder),**data))
def snapshot(top):
    """The human's checkout: every file, the index, HEAD and main."""
    files=[p for p in top.rglob('*') if p.is_file() and '.git' not in p.relative_to(top).parts]
    files+=[top/'.git'/n for n in ('HEAD','index','refs/heads/main')]
    return {str(p):p.read_bytes() for p in files}
def branches(top):
    return git(top,'for-each-ref','--format=%(refname:short)','refs/heads').split()
def untroubled(id_):
    """No task needed a second attempt. If one did, say why."""
    why=[(e['task'],e['text']) for e in api('goal',id=id_)['events'] if e['kind'] in('task.retry','task.returned','task.failed')]
    assert all(t['attempts']==0 for t in tasks(id_)),why
def swept(top,data,id_,landing=True):
    """Only the goal branch, and its landing worktree, are left."""
    until(lambda:branches(top)==['main','tyrant/'+id_] and [p.name for p in (data/'trees').glob(id_+'*') if p.is_dir()]==[id_]*landing)
def alive(pid):
    try:os.kill(pid,0)
    except ProcessLookupError:return False
    return True

def thousand():
    """Start 20 goals of 50 tasks each. Returns their ids and a check that all tasks are done."""
    many={create(f'Scale {i}',*['default']*50,maxAgents=16) for i in range(20)}
    def finished():
        v=api('overview')
        assert len(v['inbox'])<=50 and v['running']<=64
        finished.top=max(finished.top,v['running'])
        return sum(g['counts']['done'] for g in v['goals'] if g['id'] in many)==1000
    finished.top=0
    return many,finished

def edit(data,sql,rows=()):
    """Change the database of a server that runs or not."""
    db=sqlite3.connect(data/'tyrant.db',timeout=5)
    with db:db.executemany(sql,rows)
    db.close()
def limit(data,agent,profile='',hold=0,reason='',machine='',**windows):
    """Store what is known about an account: {name: (percentage left, hours until the reset)}."""
    now=time.time()
    rows=[dict(name=name.replace('_',' '),left=left,reset=int(now+hours*3600)) for name,(left,hours) in windows.items()]
    edit(data,'INSERT OR REPLACE INTO accounts(machine,agent,profile,windows,at,hold,reason) VALUES(?,?,?,?,?,?,?)',[(machine,agent,profile,json.dumps(rows),int(now*1000),int((now+hold*3600)*1000) if hold else 0,reason)])

GUIDE={'app/limits.md':"""# Limits

Every account may send 100 requests per minute.
Requests over the limit fail.

See the status page for current load.
""",'app/client.py':"""import time


def send(request):
    response = post(request)
    if response.status == 429:
        raise LimitReached()
    return response
"""}
CHANGES={'Describe the limits':{'app/limits.md':"""# Limits

Every account may send 100 requests per minute. Search counts five times.
Requests over the limit fail with status 429.
The header `Retry-After` says how many seconds to wait before the next request is accepted again.

See the status page for current load."""},
'Wait and try again':{'app/client.py':"""import time


def send(request, attempts=3):
    for attempt in range(attempts):
        response = post(request)
        if response.status != 429:
            return response
        time.sleep(int(response.headers.get('Retry-After', 1)))
    raise LimitReached()"""},
'Test the retries':{'app/test_client.py':"""from client import send


def test_waits_and_tries_again(server):
    server.replies(429, 200)
    assert send(server.request).status == 200
    assert server.count == 2"""}}
def guided(root):
    """A small project, and what the agents will write in it."""
    repository(root,'client',**GUIDE)
    (root/'files.json').write_text(json.dumps(CHANGES))

def board(width,data):
    """Goals for the browser check at one width."""
    guided(data.parent)
    many,finished=thousand()
    ids=dict(refused=create(f'Measure the build {width}','[fake:run:cargo test]',runners=[CLAUDE]),
        ask=create(f'Choose a region {width}','[fake:ask]'),
        keys=create(f'Choose a second region {width}','[fake:ask]'),
        plan=create(f'Plan a release {width}',plan=True,brief='[fake:plan]'),
        failed=create(f'Repair the build {width}','[fake:fail]'),
        finished=create(f'Tidy the docs {width}','one','two'))
    for key,want in dict(refused=['asking'],ask=['asking'],keys=['asking'],plan=['done']+['proposed']*3,failed=['failed'],finished=['done']*2).items():
        settle(ids[key],*want)
    # A paused goal keeps a retried task waiting instead of failing it again.
    goal(action='state',id=ids['failed'],state='paused')
    show=create('Show every state','plain','[fake:ask]','[fake:fail]','[fake:sleep:900]')
    goal(action='add-task',id=show,title='Wait for the region',brief='Needs the answer first.',after=[2])
    settle(show,'done','asking','failed','running','todo')
    # Only the second Claude profile is at its limit, so nothing else waits for it.
    second=api('sessions')['profiles'][1]
    limit(data,'Claude Code',second,hold=2.2,reason="You've hit your limit",Weekly=(64,90),**{'5_hour':(0,2.2)})
    waits=create(f'Compare the caches {width}','plain',runners=[dict(CLAUDE,profile=second)])
    until(finished,180)
    return dict(ids=ids,show=show,waits=waits,scale=sorted(many))

def matters(width):
    """Groups of the same question and failure, finished goals and assumptions, for the browser check."""
    ask=create(f'Pick a region {width}',*['[fake:ask]']*12,maxAgents=16)
    failed=create(f'Reach the server {width}',*['[fake:error:Cannot connect to port {n}]']*6)
    alone=create(f'Translate the docs {width}','[fake:ask]','[fake:ask:Which tone should the text have?]',mode='decide')
    settle(ask,*['asking']*12)
    settle(failed,*['failed']*6)
    settle(alone,'done','done')
    goal(action='state',id=failed,state='paused')
    ended=[create(f'Small fix {i}','plain') for i in range(6)]
    for g in ended:settle(g,'done')
    return dict(ids=dict(ask=ask,failed=failed,alone=alone),ended=ended)

def outcomes(data,*rows):
    """Fill the scorecard: (agent, model, passed at once, minutes, {problem: count})."""
    all_,at=[],int(time.time()*1000)
    for agent,model,passed,minutes,bad in rows:
        ends=['passed']*passed+[k for k,n in bad.items() for _ in range(n)]
        for i,end in enumerate(ends):
            n=len(all_)
            all_.append((f'old-{n}-1',at-n*60000,'old',n,agent,model,end,int(60*minutes*(.5+i/len(ends)))))
    edit(data,"INSERT OR IGNORE INTO tasks(goal,n,title,brief,kind,state,created,updated) VALUES('old',?,'','','work','done',1,1)",[(i,) for i in range(len(all_))])
    edit(data,"INSERT INTO outcomes(run,at,goal,n,agent,model,result,seconds) VALUES(?,?,?,?,?,?,?,?)",all_)
def lists(width,root):
    """Files for a goal with a task for each, a goal of 450 tasks, a question, and a scorecard."""
    data=root/'.tyrant'
    repository(root,'shop',**{f'src/{"deep/"*(i%2)}part_{i:02}.py':'' for i in range(60)})
    long=every('Read every page','Read {item}',[f'page {i}' for i in range(1,451)],suggested=True)
    edit(data,"UPDATE tasks SET state='done',result='Read.',updated=n WHERE goal=?",[(long,)])
    edit(data,"UPDATE goals SET state='paused' WHERE id=?",[(long,)])
    outcomes(data,('Claude Code','claude-opus-5',88,9,dict(rejected=7,check=4)),('Codex','',41,14,dict(check=12,conflict=5)),('Codex','a-model-with-a-very-long-name-2026-12-01',4,31,dict(failed=2)))
    (root/'workspace/shop/src/ odd.py').touch()
    git(root/'workspace/shop','add','-A')
    ask=[create(f'{t} {width}','[fake:ask:Which currency should the prices have?]',cwd='shop') for t in ('Show the prices','Print the receipts')]
    for g in ask:settle(g,'asking')
    return dict(ids=dict(long=long,first=ask[0],second=ask[1]))

def stop(p):
    p.terminate()
    p.wait(timeout=5)

def reap(root):
    """Kill the workers that were started from this directory, and their agents. Each leads its own process group."""
    for _ in range(50):
        rows=subprocess.run(['/bin/ps','-axww','-o','pid=,command='],capture_output=True,text=True).stdout.splitlines()
        left=[r for r in rows if f' worker --run {root}' in r or f' worker --run {root.resolve()}' in r]
        if not left:return
        for r in left:
            pid=Path(r.split(' --run ')[1])/'pid'
            for group in ([int(pid.read_text())] if pid.exists() else [])+[int(r.split()[0])]:
                try:os.killpg(group,signal.SIGKILL)
                except (ProcessLookupError,PermissionError):pass
        time.sleep(.1)

@contextmanager
def home():
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as tmp:
        root=Path(tmp)
        fixtures(root)
        try:yield root
        finally:reap(root)

def usage(root):
    """Hand Tyrant one Claude status-line event."""
    payload=dict(session_id=A,rate_limits={'five_hour':{'used_percentage':38.5,'resets_at':1900777777}})
    subprocess.run([str(BIN),'claude-usage','--data-dir',str(root/'.tyrant')],input=json.dumps(payload),text=True,check=True)

def indexed():
    wait(lambda:len(api('sessions')['sessions'])==6)

def sessions(root,data):
    """History, usage, interactive sessions, the picker, and the read-only and live modes."""
    usage(root)
    with served(root,live=True):
        indexed()
        local='Local:Codex:'+A
        default='Local:Claude Code:'+A
        other='Local:Claude Code:fixture-two'
        rows={s['id']:s for s in api('sessions')['sessions']}
        second=rows[other]['profile']
        assert rows[default]['profile']=='' and second.endswith('.claude-second')
        assert api('sessions')['profiles']==['',second]
        kid=rows[default+':agent-one']
        assert kid['child']==True and kid['parent']==A
        assert rows[default]['parent']==''
        used=api('details',id=local)
        assert used['account']['windows'][0]['left']==75 and used['association']=='matched'
        assert used['recorded']['windows'][0]['left']==28
        assert api('details',id='Local:Codex:'+B)['association']=='different'
        assert not api('details',id='studio:Codex:'+A)['account']['email']
        assert api('details',id=default)['account']['email']=='default@example.com'
        assert api('details',id=default)['recorded']['windows'][0]['left']==61.5
        # What the status line said about the limits is known to the workers' accounts too.
        until(lambda:[a['windows'][0]['left'] for a in api('overview')['accounts'] if a['agent']=='Claude Code']==[61.5])
        assert api('sessions',search='aubergine')['sessions'][0]['id']==local
        assert not api('sessions',search='NEVER_RENDER')['sessions']
        assert len(api('thread',id=local,limit=1)['messages'])==1
        assert api('thread',id=local,before=1)['messages'][0]['role']=='user'
        api('organize',id=local,org=dict(name='Friendly',labels=['urgent','Urgent','API'],group='Release',pinned=True))
        action('queue',400,id='studio:Codex:'+A,native=A,prompt='remote')
        action('queue',400,id=local,native=B,prompt='wrong')
        req=str(uuid.uuid4())
        action('queue',request=req,id=local,native=A,prompt='some\ntext')
        action('queue',400,request=req,id=local,native=A,prompt='duplicate')
        assert json.loads((root/'queued').read_text())==['queue','--thread',A,'--message','some\ntext']
        action('start',400,cwd=str(root),agent='Codex',prompt='outside')
        k=action('start',cwd='.',agent='Codex',prompt='try this')['id']
        assert k=='Local:Codex:'+C
        ver=state(k,'Running')['version']
        wait(lambda:api('thread',id=k)['output']=='Live fixture')
        action('steer',400,id=k,version=ver-1,prompt='stale')
        action('steer',id=k,version=ver,prompt='current')
        ver=state(k,'Needs you')['version']
        v=api('overview')
        item=v['inbox'][0]
        assert v['inboxTotal']==1 and item.pop('at')>0
        assert item==dict(kind='approval',session=k,title='try this',text='cargo test',cwd=str((root/'workspace').resolve()),version=ver)
        action('accept',id=k,version=ver)
        action('accept',400,id=k,version=ver)
        assert not api('overview')['inbox']
        action('send',id=k,version=state(k,'Ready')['version'],prompt='again')
        action('interrupt',id=k,version=state(k,'Running')['version'])
        state(k,'Ready')
        action('start',400,cwd='.',agent='Claude Code',profile='/nonexistent',prompt='hey')
        c=action('start',cwd='.',agent='Claude Code',prompt='hey')['id']
        action('send',id=c,version=state(c,'Ready')['version'],prompt='next')
        state(c,'Ready')
        assert api('thread',id=c)['output']=='Claude fixture: next'
        assert (root/'claude-env').read_text()==''
        c=action('start',cwd='.',agent='Claude Code',profile=second,prompt='hey')['id']
        assert state(c,'Ready')['profile']==second
        assert (root/'claude-env').read_text()==second
        pane=api('panes')[0]
        assert 'Test screen' in api('preview',**pane)['screen']
        pane['program']['pid']=25
        api('preview',400,**pane)
        held=create('Held','wait',runners=[CODEX])
        settle(held,'done')
        # A goal that uses Codex makes Tyrant ask for its limits.
        until(lambda:[(a['usable'],[w['left'] for w in a['windows']]) for a in api('overview')['accounts'] if a['agent']=='Codex']==[(True,[75,40])])
        goal(action='state',id=held,state='paused')
        goal(action='add-task',id=held,title='Later',brief='')
        goal(400,action='add-task',id=held,title='Later',brief='',after=[9])
    edit(data,"UPDATE goals SET state='active' WHERE 1=?",[(1,)])
    with served(root,'--read-only'):
        indexed()
        s=api('sessions',search='Friendly')['sessions'][0]
        assert s['org']==dict(name='Friendly',group='Release',labels=['urgent','API'],pinned=True)
        assert not s['queue']
        action('queue',400,id=local,native=A,prompt='disabled')
        goal(400,action='state',id=held,state='paused')
        time.sleep(1.5)
        assert states(held)==['done','todo'] and len(list((root/'.tyrant/runs').iterdir()))==1
    with served(root,live=True):
        indexed()
        settle(held,'done','done')
        assert api('details',id=default)['account']['email']=='default@example.com'
        assert api('details',id=other)['account']['email']=='second@example.com'

def basics(root,data):
    """Validation, shared goals, questions and plans."""
    # An older version left the folder open.
    data.mkdir()
    data.chmod(0o755)
    with served(root,'--max-agents','64'):
        # Validation, and one request ID works once.
        ok=dict(action='create',title='x',cwd='.',runners=[CODEX],vision='',watch=dict(aims=[dict(text='y')]))
        second=until(lambda:api('sessions')['profiles'])[1]
        for bad in [dict(runners=[CLAUDE,dict(CLAUDE,profile=second)]),dict(title=''),dict(title='x'*161),dict(brief='x'*16001),dict(cwd=str(root)),dict(maxAgents=65),dict(runners=[]),dict(runners=[dict(CODEX,profile='p')]),dict(runners=[dict(CLAUDE,profile='/none')]),dict(runners=[dict(CODEX,model='--flag')]),dict(request='')]:
            goal(400,**dict(ok,**bad))
        assert api('goal',400,id='missing')['error']=='Unknown goal'
        assert api('overview')==dict(goals=[],inbox=[],suggested=[],inboxTotal=0,inboxTasks=0,running=0,capacity=64,revision=0,accounts=[],machines=[],signed=[],reserve=10,trouble='')
        # Nobody else can read what is here, and no other site can load it.
        for path in (data,data/'runs'):
            assert not path.exists() or path.stat().st_mode&0o777==0o700,path
        assert {f.name:oct(f.stat().st_mode&0o777) for f in data.glob('tyrant.db*')}=={n:'0o600' for n in ('tyrant.db','tyrant.db-wal','tyrant.db-shm')}
        for path in ('/','/app.js'):
            told=urllib.request.urlopen(base+path,timeout=4).headers
            assert (told['Cache-Control'],told['Cross-Origin-Resource-Policy'])==('no-store','same-origin')
        req=str(uuid.uuid4())
        g=goal(request=req,**ok)['id']
        goal(400,request=req,**ok)
        goal(action='state',id=g,state='done')
        # Two agents share one goal.
        before=api('overview')['revision']
        at=int(time.time()*1000)-1
        g=create('Trio','one','two','three')
        settle(g,'done','done','done')
        assert all(f.stat().st_mode&0o777==0o700 for f in [data/'runs',*(data/'runs').iterdir()])
        v=api('goal',id=g)
        assert [t['result'] for t in v['tasks']]==[f'Finished: Trio {i}' for i in (1,2,3)]
        assert sorted(n['text'] for n in v['notes'])==[f'note from Trio {i}' for i in (1,2,3)]
        assert {t['runner']['agent'] for t in v['tasks']}=={'Codex','Claude Code'}
        assert all(t['session'].startswith('Local:'+t['runner']['agent']+':') for t in v['tasks'])
        v2=api('overview',since=at)
        assert v2['revision']>before and v2['digest']==dict(done=3,failed=0,asked=0,finished=1)
        row=next(x for x in v2['goals'] if x['id']==g)
        assert row['finished'] and row['doneHour']==3 and 'digest' not in api('overview')
        for t in v['tasks']:
            if t['runner']['agent']=='Claude Code':
                row=until(lambda:next((s for s in api('sessions')['sessions'] if s['id']==t['session']),None))
                assert (row['goal'],row['task'])==(g,t['n'])
        # A question waits for the human.
        g=create('Ask','[fake:ask]')
        settle(g,'asking')
        goal(action='add-task',id=g,title='Deploy',brief='x'*900,after=[1])
        item,=inbox(g)
        assert item['waiting']==1 and [t['ready'] for t in tasks(g)]==[False,False]
        assert len(tasks(g)[1]['brief'])<410 and len(api('task',id=g,n=2)['task']['brief'])==900
        assert api('task',400,id=g,n=3)['error']=='Unknown task'
        assert (item['kind'],item['text'],item['options'],item['task'])==('ask','Which region?',['eu','us'],1)
        goal(400,action='answer',id=g,n=1,answer=' ')
        goal(action='answer',id=g,n=1,answer='eu-west')
        goal(400,action='retry',id=g,n=1)
        settle(g,'done','done')
        assert 'eu-west' in tasks(g)[0]['result'] and tasks(g)[0]['attempts']==0
        # The inbox is capped, its total is not.
        g=create('Crowd',*[f'[fake:ask:Question {i}?]' for i in range(60)],maxAgents=64)
        settle(g,*['asking']*60)
        v=api('overview')
        assert len(v['inbox'])==50 and v['inboxTotal']>=60 and v['inboxTasks']>=60
        assert goal(action='cancel',id=g,ns=[*range(1,61)])==dict(done=60,skipped=0)
        assert not inbox(g)
        # A plan is approved, runs in order and finishes the goal.
        g=create('Plan',plan=True,brief='[fake:plan]')
        settle(g,'done','proposed','proposed','proposed')
        item,=inbox(g)
        assert (item['kind'],item['count'],item['text'])==('plan',3,'Step one; Step two; Step three')
        goal(action='approve-plan',id=g)
        settle(g,*['done']*4)
        ids={(e['kind'],e['task']):e['id'] for e in api('goal',id=g)['events']}
        assert ids['task.done',2]<ids['task.started',3]<ids['task.done',3]<ids['task.started',4]
        assert [i['kind'] for i in inbox(g)]==['finished']
        goal(action='state',id=g,state='done')
        assert not inbox(g)

def failures(root,data):
    """Attempts that fail, their reasons and dependencies that are given up."""
    with served(root,'--max-agents','64'):
        # Three failures give up. A retry starts over.
        g=create('Fail','[fake:fail]')
        settle(g,'failed')
        assert tasks(g)[0]['attempts']==3 and [i['kind'] for i in inbox(g)]==['failed']
        # Transcripts of the earlier attempts belong to the goal too.
        used=[json.loads((data/'runs'/f'{g}-1-{i}'/'spec.json').read_text()) for i in (1,2,3)]
        used={'Local:Claude Code:'+s['session'] for s in used if s['agent']=='Claude Code'}
        assert used and until(lambda:used<={s['id'] for s in api('sessions')['sessions'] if s.get('goal')==g})
        goal(action='state',id=g,state='paused')
        goal(action='retry',id=g,n=1)
        assert (states(g),tasks(g)[0]['attempts'],inbox(g))==(['todo'],0,[])
        # The reason a run failed reaches the human, from either agent.
        g=create('Error','[fake:error]','[fake:error]')
        settle(g,'failed','failed')
        assert {i['text'] for i in inbox(g)}=={"The agent failed: The 'x' model is not supported"}
        # A goal that is put away needs nothing, whatever its tasks say.
        goal(action='state',id=g,state='done')
        row=next(x for x in api('overview')['goals'] if x['id']==g)
        assert not inbox(g) and row['needs']==0 and row['counts']['failed']==2
        # A cancelled dependency does not hold up the next task.
        g=create('Skip','[fake:ask]')
        goal(action='add-task',id=g,title='Next',brief='',after=[1])
        settle(g,'asking','todo')
        goal(action='cancel',id=g,n=1)
        settle(g,'cancelled','done')
        assert '(cancelled)' in json.loads((data/'runs'/(g+'-2-1')/'spec.json').read_text())['prompt']

def reviews(root,data):
    """Work that another agent checks."""
    with served(root,'--max-agents','64'):
        # The other agent reviews. A rejected task is done again.
        g=create('Review','plain',review=True)
        settle(g,'done','done')
        work,check=tasks(g)
        assert check['kind']=='review' and check['target']==1
        assert work['runner']['agent']!=check['runner']['agent']
        g=create('Redo','[fake:reviewfail]',review=True)
        settle(g,'done','done','done')
        assert tasks(g)[0]['attempts']==1 and tasks(g)[0]['feedback']=='Add a test'
        # Work that no review could check waits for the human, who can have it reviewed again.
        g=create('Crash','[fake:reviewcrash]',review=True)
        settle(g,'failed','cancelled')
        i,=inbox(g)
        assert (i['kind'],i['unreviewed'],i['task'])==('failed',True,1) and i['text'].startswith('No reviewer could check this work: The reviewer gave no verdict.')
        goal(action='state',id=g,state='paused')
        goal(action='retry',id=g,n=1)
        assert states(g)==['checking','todo'] and not inbox(g)
        goal(action='state',id=g,state='active')
        settle(g,'failed','cancelled')
        assert len(list((data/'runs').glob(g+'-1-*')))==1
        goal(action='accept',id=g,n=1)
        assert states(g)==['done','cancelled'] and [i['kind'] for i in inbox(g)]==['finished']
        # Deciding about the work stops its review. Cancelling the review accepts the work.
        for n,action_ in [(1,'accept'),(2,'cancel')]:
            g=create('Decide','[fake:reviewsleep]',review=True)
            settle(g,'checking','running')
            goal(action=action_,id=g,n=n)
            assert states(g)==['done','cancelled'] and [i['kind'] for i in inbox(g)]==['finished']
            assert goal(400,action='retry',id=g,n=2)['error']=='This review is no longer needed.'
            code=data/'runs'/(g+'-2-1')/'exit'
            assert until(lambda:code.exists() and code.read_text())=='-1'

def workers(root,data):
    """Processes that are stopped, vanish or are mistaken for others."""
    with served(root,'--max-agents','64'):
        # Cancelling stops the worker's agent and ignores its result.
        g=create('Cancel','[fake:slow]')
        settle(g,'running')
        goal(action='cancel',id=g,n=1)
        code=data/'runs'/(g+'-1-1')/'exit'
        assert until(lambda:code.exists() and code.read_text())=='-1'
        assert states(g)==['cancelled']
        # A worker that vanishes without a trace counts as a failed attempt.
        g=create('Vanish','[fake:slow]')
        pid=data/'runs'/(g+'-1-1')/'pid'
        until(pid.exists)
        for name in ('wpid','pid'):os.killpg(int((pid.parent/name).read_text()),signal.SIGKILL)
        settle(g,'done')
        assert tasks(g)[0]['attempts']==1 and not (pid.parent/'exit').exists()
        # A reused process id is neither mistaken for the worker nor signalled.
        g=create('Reuse','[fake:slow]','[fake:slow]')
        dirs=[data/'runs'/f'{g}-{n}-1' for n in (1,2)]
        until(lambda:all((d/'pid').exists() for d in dirs))
        other=subprocess.Popen([sys.executable,'-c','import time;time.sleep(60)'])
        try:
            for d in dirs:
                for name in ('wpid','pid'):
                    os.killpg(int((d/name).read_text()),signal.SIGKILL)
                    (d/name).write_text(str(other.pid))
            goal(action='cancel',id=g,n=1)
            settle(g,'cancelled','done')
            assert tasks(g)[1]['attempts']==1 and other.poll() is None
        finally:
            other.kill()
            other.wait()
        g=create('Settings','plain')
        settle(g,'done')
        # Settings change between tasks. Write access reaches both agents.
        goal(action='update',id=g,title='Renamed',write=True,maxAgents=1)
        for _ in range(2):goal(action='add-task',id=g,title='Edit',brief='',after=[1])
        settle(g,'done','done','done')
        v=api('goal',id=g)['goal']
        assert (v['title'],v['write'],v['maxAgents'],v['brief'],len(v['runners']))==('Renamed',True,1,'Test goal',2)
        assert {t['runner']['agent'] for t in tasks(g)[1:]}=={'Codex','Claude Code'}

def taken(root,data):
    """The human goes on with what an agent is doing, and it lands like any other work."""
    top=repository(root,'bench',**{'app/a.txt':'a'})
    with served(root,'--max-agents','64'):
        for runner in (CLAUDE,CODEX):
            g=isolated('bench','Take '+runner['agent'],'[fake:sleep:900]','[fake:sleep:900]','[fake:write:later.txt:x]',runners=[runner])
            until(lambda:all((data/'runs'/f'{g}-{n}-1'/'pid').exists() for n in (1,2)))
            tree=lambda n,i=1:data.resolve()/'trees'/f'{g}-{n}-{i}'
            (tree(1)/'agent.txt').write_text('by the agent')
            if runner is CODEX:until(lambda:(data/'runs'/f'{g}-1-1'/'out.jsonl').read_text().strip())
            line=api('resume',id=g,n=1)['command']
            cd,stop,resume=line.split('; ')
            assert cd==f'cd {tree(1)}' and stop==f'{BIN} goal take {g} 1',line
            assert re.fullmatch('codex resume [0-9a-f-]{36}' if runner is CODEX else 'env -u CLAUDE_CONFIG_DIR claude --resume [0-9a-f-]{36}',resume),resume
            # Nothing happens before the human runs it. Then the agent ends, and nobody else starts.
            assert states(g)[0]=='running'
            pid=int((data/'runs'/f'{g}-1-1'/'pid').read_text())
            assert 'stopped' in command(root,'take',g,'1','--yes') and not alive(pid)
            assert states(g)[0]=='asking' and tasks(g)[0]['yours'] and not tasks(g)[1]['yours']
            assert resume.split()[-1]==tasks(g)[0]['session'].split(':')[-1]
            card,=[i for i in inbox(g) if i.get('yours')]
            assert card['text']==f'You took over #1: Take {runner["agent"]} 1' and card['count']==1
            # Once more goes on in the same place, and its files stay there.
            assert 'No agent works on #1' in command(root,'take',g,'1','--yes')
            assert api('resume',id=g,n=1)['command']==cd+'; '+resume
            time.sleep(1)
            assert (tree(1)/'agent.txt').exists()
            (tree(1)/'human.txt').write_text('by the human')
            assert 'human.txt' in api('goal-diff',id=g,n=1)['diff']
            (tree(1)/'more.txt').write_text('and more')
            goal(action='accept',id=g,n=1)
            until(lambda:states(g)[0]=='done')
            assert {'agent.txt','human.txt','more.txt'}<=set(git(top,'ls-tree','--name-only','tyrant/'+g).split())
            until(lambda:not tree(1).exists())
            # Or an agent goes on from there.
            command(root,'take',g,'2','--yes')
            (tree(2)/'half.txt').write_text('half')
            goal(action='answer',id=g,n=2,answer='Go on')
            until(lambda:(data/'runs'/f'{g}-2-2'/'pid').exists())
            assert 'half.txt' in git(top,'ls-tree','--name-only',f'tyrant/{g}-2-1')
            assert f'git diff --binary tyrant/{g}...tyrant/{g}-2-1 | git apply' in json.loads((data/'runs'/f'{g}-2-2'/'spec.json').read_text())['prompt']
            goal(action='cancel',id=g,n=2,discard=True)
            until(lambda:not any(b.startswith(f'tyrant/{g}-') for b in branches(top)))
            assert [t['state'] for t in tasks(g)]==['done','cancelled','done']
def permitted(root,data):
    """What an agent was refused can be allowed, for its goal or for all goals of the vision."""
    with served(root,'--max-agents','64'):
        v=goal(action='create',title='Well tested',cwd='site',runners=[CLAUDE],vision='',watch=dict(aims=[dict(text='It is good',taste=True)]))['id']
        goal(action='state',id=v,state='paused')
        own=dict(runners=[CLAUDE],vision=v)
        g=isolated('site','Build it','[fake:run:cargo test]','[fake:run:docker ps]',**own)
        settle(g,'asking','asking')
        # The same question, and each with what it was refused.
        denied=[t['denied'] for t in tasks(g)]
        assert dict(run='cargo test',usual=True) in denied[0] and dict(run='cargo build',usual=True) in denied[0]
        assert denied[1]==[dict(run='docker ps',usual=False)]
        i,=inbox(g)
        assert i['kind']=='ask' and i['denied']==denied[0]
        allow=lambda expected=200,**more:goal(expected,**dict(dict(action='permit',id=g,n=1,commands=['cargo test']),**more))
        for bad in ([],['a(b'],['x'*300],'cargo'):allow(400,commands=bad)
        allow(400,n=9)
        assert not api('goal',id=g)['goal']['commands']
        allow(vision=True)
        settle(g,'done','asking')
        seen=api('goal',id=g)['goal']
        assert seen['commands']==[] and seen['inherits']==['cargo test']==api('goal',id=v)['goal']['commands']
        assert tasks(g)[0]['denied']==[] and 'cargo test' in api('task',id=g,n=1)['task']['answer']
        allow(n=2,commands=['docker ps'])
        settle(g,'done','done')
        assert api('goal',id=g)['goal']['commands']==['docker ps']
        # The next goal of this vision does not meet the same wall.
        later=isolated('site','Build more','[fake:run:cargo test]',**own)
        settle(later,'done')
        prompt=json.loads((data/'runs'/f'{later}-1-1'/'spec.json').read_text())['prompt']
        # It is watched while it works, and its conversation goes on elsewhere afterwards.
        slow=isolated('site','Take a while','[fake:slow]',**own)
        settle(slow,'running')
        session=tasks(slow)[0]['session']
        assert api('terminal',id=slow,n=1)==dict(place='Tyrant agents',shown=True)==api('terminal',id=slow,n=1)
        opened=[json.loads(l) for l in (root/'rex-log').read_text().splitlines()]
        assert len(opened)==1 and opened[0][-3:-1]==['follow','--run'] and opened[0][-1].endswith(f'/runs/{slow}-1-1'),opened
        settle(slow,'done')
        assert 'is done' in api('terminal',400,id=slow,n=1)['error']
        until(lambda:session in [s['id'] for s in api('sessions')['sessions']])
        assert api('resume',id=session)['command']==f"cd {(root/'workspace/site').resolve()}; env -u CLAUDE_CONFIG_DIR claude --resume {session.split(':')[-1]}"
        api('resume',400,id='Local:Codex:x')
        assert '## What you may run' in prompt and '`cargo test`' in prompt and 'docker ps' not in prompt
def guards(root,data):
    """What a repository may run, work that did not land, and agents that are silent or stuck."""
    log=root/'hooks'
    log.touch()
    hook=json.dumps(dict(hook=f'echo $TYRANT_RUN >>{log}'))
    top=repository(root,'site',**{'.claude/settings.json':hook})
    assert subprocess.run([BIN,'--max-hours','73'],env=dict(HOME=str(root)),capture_output=True,text=True).returncode
    permitted(root,data)
    with served(root,'--max-agents','64','--max-hours','2'):
        # Claude Code follows the hooks of a project only if the human trusts it, and never in a review.
        own=dict(runners=[CLAUDE],review=True)
        plain=isolated('site','Plain','a',**own)
        trusted=isolated('site','Trusted','a','[fake:write:.claude/more.json:x]',trust=True,**own)
        goal(action='add-task',id=trusted,title='Later',brief='',after=[1,2])
        plan=create('Plan',plan=True,brief='[fake:plan]',cwd='site',trust=True,runners=[CLAUDE])
        settle(plain,'done','done')
        settle(trusted,*['done']*6)
        settle(plan,'done',*['proposed']*3)
        assert sorted(log.read_text().split())==sorted([trusted+'-1-1',trusted+'-2-1',plan+'-1-1'])
        asked=isolated('site','Asked','a',trust=True,suggested=True)
        i,=inbox(asked)
        assert i['trustAsked'] and not api('goal',id=asked)['goal']['trust']
        # Work that did not land goes only if the human says so.
        g=isolated('site','Lost','[fake:write:a.txt:a][fake:fail]','[fake:write:b.txt:b]')
        settle(g,'failed','done')
        swept_=lambda:[b for b in branches(top) if b.startswith(f'tyrant/{g}-')]
        assert [t['unlanded'] for t in tasks(g)]==[True,False]
        assert goal(400,action='state',id=g,state='done')['error']=='1 task has work that did not land.'
        assert swept_() and api('goal',id=g)['goal']['state']=='active'
        goal(action='state',id=g,state='done',discard=True)
        until(lambda:not swept_())
        # Files that no branch has go only if the human names them.
        g=isolated('site','Nested','[fake:nest][fake:fail]')
        settle(g,'failed')
        kept=[data.resolve()/'trees'/f'{g}-1-{i}' for i in (1,2,3)]
        until(lambda:all((p/'lib/x').exists() for p in kept))
        for args in (dict(action='cancel',n=1),dict(action='state',state='done')):
            error=goal(400,id=g,**args)['error']
            assert str(kept[0]) in error and error.endswith('They will be deleted.'),error
        assert all((p/'lib/x').exists() for p in kept) and states(g)==['failed']
        goal(action='cancel',id=g,n=1,discard=True)
        until(lambda:not any(p.exists() for p in kept))
        # A task that says nothing for long, and one that never ends.
        g=create('Quiet','[fake:sleep:60]',runners=[CODEX])
        out=data/'runs'/(g+'-1-1')/'out.jsonl'
        until(lambda:out.exists() and out.read_text())
        assert 'quiet' not in tasks(g)[0]
        for name in ('out.jsonl','err.txt'):os.utime(out.parent/name,(time.time()-1530,)*2)
        assert tasks(g)[0]['quiet']==25
        spec=json.loads((out.parent/'spec.json').read_text())
        assert spec['hours']==2
        far=data/'runs'/'late-1-1'
        far.mkdir()
        (far/'spec.json').write_text(json.dumps(dict(spec,hours=.0001)))
        begin=time.monotonic()
        subprocess.run([BIN,'worker','--run',far],env=dict(HOME=str(root),PATH=str(root)),check=True,timeout=20)
        assert time.monotonic()-begin<9 and (far/'exit').read_text()=='-1'
        assert (far/'late').read_text()=='The agent ran for more than 0.0001 hours.' and not alive(int((far/'pid').read_text()))
        goal(action='cancel',id=g,n=1)
        until((out.parent/'exit').exists)

def again(root,data):
    """Interactive sessions are managed again after the server was killed."""
    (root/'history').touch()
    codex='Local:Codex:'+C
    work=str((root/'workspace').resolve())
    def row(id_):return next((s for s in api('sessions')['sessions'] if s['id']==id_),{})
    def start_(prompt,**more):return action('start',cwd='.',agent='Claude Code',prompt=prompt,**more)['id']
    def aged():
        # As if nobody had worked in any session lately.
        for p in [*(root/'.codex/sessions').glob('*'),*root.glob('.claude*/projects/again/*')]:os.utime(p,(time.time()-120,)*2)
    def turn(id_):return data/'turns'/id_.split(':')[2]
    def read(name):return [json.loads(l) for l in (root/name).read_text().splitlines()]
    with served(root) as up:
        second=until(lambda:api('sessions')['profiles'])[1]
        action('start',cwd='.',agent='Codex',prompt='try this')
        action('interrupt',id=codex,version=state(codex,'Running')['version'])
        state(codex,'Ready')
        quick=start_('hey',profile=second,model='opus')
        state(quick,'Ready')
        assert not turn(quick).exists()
        slow,lost=start_('[fake:sleep:3] slow'),start_('[fake:sleep:60] lost')
        action('forget',400,id=slow,version=row(slow)['version'])
        pids=until(lambda:all((turn(i)/'pid').exists() for i in (slow,lost)) and [int((turn(lost)/n).read_text()) for n in ('wpid','pid')])
        assert turn(slow).stat().st_mode&0o77==0
        until(lambda:len(read('turns'))==3)
        up[0].kill()
    for pid in pids:os.killpg(pid,signal.SIGKILL)
    # Another process has its number now.
    (turn(lost)/'wpid').write_text(str(os.getpid()))
    aged()
    with served(root) as up:
        assert until(lambda:row(slow).get('managed') and row(slow))['status']=='Running'
        state(lost,'Failed')
        assert not (root/'resumed').exists() and len(read('turns'))==3
        action('send',id=quick,version=state(quick,'Ready')['version'],prompt='next')
        state(quick,'Ready')
        assert api('thread',id=quick)['output']=='Claude fixture: next'
        last=read('turns')[-1]
        assert last==dict(cwd=work,run=None,args=['-p','--output-format','stream-json','--verbose','--permission-mode','plan','--permission-prompts','none','--resume',quick.split(':')[2],'--model','opus']),last
        assert (root/'claude-env').read_text()==second
        ver=state(codex,'Ready')['version']
        (root/'other-thread').touch()
        assert 'another thread' in action('send',400,id=codex,version=ver,prompt='more')['error']
        (root/'other-thread').unlink()
        action('send',400,id=codex,version=ver,prompt='stale')
        action('send',id=codex,version=state(codex,'Ready')['version'],prompt='more')
        state(codex,'Running')
        assert read('resumed')==[dict(threadId=C,cwd=work,sandbox='read-only',approvalPolicy='on-request',excludeTurns=True)]*2
        state(slow,'Ready')
        assert api('thread',id=slow)['output']=='Claude fixture: [fake:sleep:3] slow'
        until(lambda:len(api('thread',id=slow)['messages'])==2)
        assert not list((data/'turns').iterdir())
        up[0].kill()
    with served(root):
        # The transcript of this one is new, so somebody may be there.
        s=until(lambda:row(codex).get('managed') and row(codex))
        assert s['status']=='Open elsewhere' and 'Close it there first' in api('thread',id=codex)['error']
        action('send',400,id=codex,version=s['version'],prompt='on')
        action('take',id=quick,version=row(quick)['version'])
        action('send',id=quick,version=state(quick,'Ready')['version'],prompt='on')
        aged()
        s=until(lambda:row(codex)['status']=='Interrupted' and row(codex))
        assert api('thread',id=codex)['error']=='Tyrant was restarted while this agent was working. Send a message to go on.'
        action('send',id=codex,version=s['version'],prompt='on')
        action('forget',400,id=codex,version=state(codex,'Running')['version'])
        action('interrupt',id=codex,version=row(codex)['version'])
        action('forget',id=codex,version=state(codex,'Ready')['version'])
        assert not row(codex).get('managed') and api('thread',id=codex)['messages']
        state(quick,'Ready')
    db=sqlite3.connect(data/'tyrant.db')
    assert {i for i, in db.execute("SELECT 'Local:'||agent||':'||native FROM managed")}=={quick,slow,lost}
    db.close()

def restart(root,data):
    """Workers outlive the server."""
    with served(root,'--max-agents','64'):
        g=create('Restart',*['[fake:slow]']*4,maxAgents=2)
        # Stop only once the launched agents exist: a task is saved as running just before its launch.
        until(lambda:'running' in states(g) and all((data/'runs'/f'{g}-{t["n"]}-1'/'pid').exists() for t in tasks(g) if t['state']=='running'))
        assert 'done' not in states(g)
    with served(root,'--max-agents','64'):
        settle(g,*['done']*4)
        assert all(t['attempts']==0 for t in tasks(g))
    # As if the server had ended between saving a task as running and making its folder.
    edit(data,"UPDATE tasks SET state='running',run=goal||'-1-9',updated=? WHERE goal=? AND n=1",[(int(time.time()*1000),g)])
    begin=time.monotonic()
    with served(root,'--max-agents','64'):
        settle(g,*['done']*4,seconds=15)
        t=tasks(g)[0]
        assert time.monotonic()-begin<15 and t['attempts']==0 and t['run']!=g+'-1-9'
        assert any(e['text'].endswith('Tyrant ended before the agent started') for e in api('goal',id=g)['events'])

def limits(root,data):
    """Accounts at their usage limit, and answers that later tasks know."""
    def account(agent):
        return next(a for a in api('overview')['accounts'] if a['agent']==agent)
    def summary(id_):
        return next(g for g in api('overview')['goals'] if g['id']==id_)
    def prompt(id_,n):
        return json.loads((data/'runs'/f'{id_}-{n}-1'/'spec.json').read_text())['prompt']
    def count(id_,kind):
        return sum(e['kind']==kind for e in api('goal',id=id_)['events'])
    with served(root,'--max-agents','64'):
        # A goal without another account waits, and asks nobody.
        g=create('Alone','[fake:limit:claude]',runners=[CLAUDE])
        until(lambda:summary(g)['waitingUntil'])
        now=time.time()*1000
        a=account('Claude Code')
        assert now+60000<summary(g)['waitingUntil']==api('goal',id=g)['goal']['waitingUntil']==a['hold']<=now+120000
        assert not a['usable'] and a['windows'][0]['left']==0 and a['reason']=="You've hit your limit"
        t,=tasks(g)
        assert (t['state'],t['attempts'])==('todo',0) and 'usage limit' in t['feedback'] and not api('overview')['inbox']
        time.sleep(1.2)
        assert count(g,'task.started')==1
        # The human can try again at any time.
        goal(action='resume-account',agent='Claude Code',profile='')
        goal(400,action='resume-account',agent='Claude Code',profile='/none')
        until(lambda:count(g,'task.limited')==2)
        assert count(g,'task.started')==2 and tasks(g)[0]['attempts']==0
        goal(action='cancel',id=g,n=1)
        goal(action='resume-account',agent='Claude Code',profile='')
        # Work moves to the account that has room, whichever that is.
        for name,full,other in [('claude','Claude Code','Codex'),('codex','Codex','Claude Code')]:
            g=create('Shared '+name,*[f'[fake:limit:{name}]']*4)
            settle(g,*['done']*4)
            assert {(t['runner']['agent'],t['attempts']) for t in tasks(g)}=={(other,0)}
            assert account(full)['hold']>time.time()*1000 and account(other)['usable'] and count(g,'task.limited')>0
            goal(action='resume-account',agent=full,profile='')
        # Without live checks nobody asks Codex.
        assert account('Codex')['windows']==[]
        # An answer is known to every later task of the goal.
        g=create('Decide','[fake:ask]')
        goal(action='add-task',id=g,title='Later',brief='',after=[1])
        settle(g,'asking','todo')
        goal(action='answer',id=g,n=1,answer='eu-west')
        settle(g,'done','done')
        line='Decision: Which region? → eu-west'
        assert dict(api('goal',id=g)['notes'][0],at=0)==dict(at=0,task=1,text=line)
        assert '\n- '+line+'\n' in prompt(g,2)
        # An agent that is not installed is no failure of the task. Others go on.
        (root/'codex').rename(root/'codex-away')
        g=create('Missing',*['plain']*4,maxAgents=2)
        settle(g,*['done']*4)
        a=account('Codex')
        assert {(t['runner']['agent'],t['attempts']) for t in tasks(g)}=={('Claude Code',0)}
        assert (a['reason'],a['absent'],a['usable'])==('codex was not found',True,False) and 500<a['hold']/1000-time.time()<=600
        g=create('Nobody','plain',runners=[CODEX])
        until(lambda:summary(g)['waitingWhy']=='codex was not found')
        assert (states(g),count(g,'task.started'),inbox(g))==(['todo'],0,[])
        assert 'waits: codex was not found' in command(root,'list')
        (root/'codex-away').rename(root/'codex')
        goal(action='resume-account',agent='Codex',profile='')
        settle(g,'done')
    # The human's share of an account is left alone.
    for agent in ('Codex','Claude Code'):limit(data,agent,Weekly=(40 if agent=='Codex' else 60,24))
    with served(root,'--reserve','50'):
        assert api('overview')['reserve']==50 and not account('Codex')['usable']
        g=create('Reserve',*['plain']*4)
        settle(g,*['done']*4)
        assert {t['runner']['agent'] for t in tasks(g)}=={'Claude Code'}
        g=create('Reserved','plain',runners=[CODEX])
        assert until(lambda:summary(g)['waitingUntil'])>time.time()*1000+23*3600000
        time.sleep(1.2)
        assert states(g)==['todo'] and not list((data/'runs').glob(g+'*'))

def trees(root,data):
    """Tasks in worktrees of their own: landing, conflicts, checks, reviews and the merge."""
    names=('ten','clash','bad','review','stop','part')
    top={name:repository(root,name) for name in names}
    before={name:snapshot(t) for name,t in top.items()}
    pid=root/'checking'
    with served(root,'--max-agents','64'):
        # Only a repository with a commit can be isolated.
        no='This folder is not a Git repository with a commit.'
        ok=dict(action='create',title='x',cwd='.',write=True,runners=[CODEX])
        assert goal(400,isolate=True,**ok)['error']==no
        for bad in (dict(check='x'*2001),dict(commands=['x']*31),dict(commands=['a(b)']),dict(commands=['a,b']),dict(commands=['a\nb']),dict(commands=[''])):goal(400,**ok,**bad)
        g=goal(**ok)['id']
        v=api('goal',id=g)
        assert (v['goal']['isolate'],v['goal']['branch'],v['goal']['base'])==(False,'','') and 'changes' not in v
        assert goal(400,action='update',id=g,isolate=True)['error']==no
        assert api('goal-diff',400,id=g)['error']=='This goal has no branch.'
        g=goal(**dict(ok,cwd='ten',plan=False))['id']
        assert api('goal',id=g)['goal']['isolate']
        goal(action='update',id=g,write=False)
        assert not api('goal',id=g)['goal']['isolate']
        goal(action='update',id=g,write=True,isolate=True)
        v=api('goal',id=g)['goal']
        assert v['isolate'] and v['base']=='main' and v['branch']=='tyrant/'+g and not v['started']
        # Everything at once.
        ten=isolated('ten','Ten',*[f'[fake:write:{i}.txt:file {i}]' for i in range(10)],folder='/app',maxAgents=10)
        clash=isolated('clash','Clash','[fake:write:line.txt:A]','[fake:sleep:1][fake:write:line.txt:B]')
        bad=isolated('bad','Bad','[fake:write:bad.txt:x]',check='echo looking; test ! -f bad.txt')
        review=isolated('review','Seen','[fake:write:seen.txt:look here]',folder='/app',review=True,runners=[CLAUDE],commands=['cargo test','npm run lint'],plan=True)
        shared=create('Shared','[fake:write:bad.txt:x]',write=True,check='test -f good.txt')
        halt=isolated('stop','Stop','[fake:write:a.txt:a]',check=f'echo $$ >{pid}; /bin/sleep 60; true')
        part=isolated('part','Part','[fake:write:half.txt:half][fake:fail]')
        # Ten tasks side by side all land. The human's checkout does not change.
        settle(ten,*['done']*10)
        swept(top['ten'],data,ten)
        shown=git(top['ten'],'ls-tree','--name-only','tyrant/'+ten,'app/').split()
        assert shown==[f'app/{i}.txt' for i in range(10)]+['app/line.txt']
        assert snapshot(top['ten'])==before['ten'] and git(top['ten'],'status','--porcelain')==''
        # The two goals made on this repository above have no agents, so no branch.
        assert all(t['commit'] and not t['landing'] for t in tasks(ten))
        want=dict(files=10,added=10,removed=0,commits=10,merged=False)
        until(lambda:api('goal',id=ten)['changes']==want)
        assert until(lambda:[(i['kind'],i['base'],i['changes']) for i in inbox(ten) if i.get('changes')==want])==[('finished','main',want)]
        assert git(top['ten'],'log','--merges','--format=%s','tyrant/'+ten).count('Ten 3 (#3)')==1
        assert f'Tyrant goal {ten}, task 3' in git(top['ten'],'log','--no-merges','--format=%b','tyrant/'+ten)
        d=api('goal-diff',id=ten,n=3)
        assert '+++ b/app/2.txt' in d['diff'] and '+file 2' in d['diff'] and d['diff'].count('diff --git')==1 and not d['clipped']
        d=api('goal-diff',id=ten)
        assert d['diff'].count('diff --git')==10 and '10 files changed' in d['stat']
        error='Agents already work on this goal. Start a new goal to change this.'
        assert goal(400,action='update',id=ten,isolate=False)['error']==error
        goal(action='update',id=ten,isolate=True,title='Ten')
        # Two tasks change one line. The second one hears about it and tries again.
        settle(clash,'done','done')
        swept(top['clash'],data,clash)
        t=tasks(clash)[1]
        assert t['attempts']==1 and t['feedback'].startswith('Your work conflicts with work that landed meanwhile, in: line.txt.') and f'tyrant/{clash}-2-1' in t['feedback']
        assert git(top['clash'],'show',f'tyrant/{clash}:line.txt').split()==['A','B']
        # A failed check returns the work with its output.
        settle(bad,'done')
        t,=tasks(bad)
        assert (t['attempts'],t['feedback'])==(1,'The check failed (exit 1): looking')
        assert git(top['bad'],'ls-tree','--name-only','tyrant/'+bad).split()==['app','good.txt']
        spec=json.loads((data/'runs'/(bad+'-1-1')/'spec.json').read_text())
        assert 'only counts if it passes: echo looking' in spec['prompt'] and 'your own copy' in spec['prompt']
        # Without worktrees the check runs in the shared folder.
        settle(shared,'done')
        assert tasks(shared)[0]['feedback']=='The check failed (exit 1): ' and (root/'workspace/good.txt').exists()
        # The reviewer sees the change in the worktree, then it lands.
        settle(review,'done','done','done')
        swept(top['review'],data,review)
        seen,=[r for r in map(json.loads,(root/'reviews').read_text().splitlines()) if '# Goal: Seen' in r['prompt']]
        tree=(data/'trees').resolve()
        assert seen['cwd']==str(tree/(review+'-2-1')/'app') and f'git diff tyrant/{review}...HEAD' in seen['prompt'] and '+look here' in seen['prompt'] and '1 file changed' in seen['prompt'] and 'read-only access' in seen['prompt']
        # What Claude Code may run without asking.
        argv={r['cwd']:r['args'] for r in map(json.loads,(root/'argv').read_text().splitlines())}
        own=['Bash(cargo test:*)','Bash(npm run lint:*)']
        used=[json.loads((data/'runs'/f'{review}-{n}-1'/'spec.json').read_text()) for n in (1,2,3)]
        assert used[0]['cwd']==str(tree/review/'app') and not used[0]['write']
        assert argv[used[0]['cwd']]==[*OWN,*OFF,'--allowedTools',*own]
        rows=[r['args'] for r in map(json.loads,(root/'argv').read_text().splitlines()) if r['cwd']==seen['cwd']]
        # Only work may take over an earlier attempt.
        assert rows==[[*OWN,*OFF,'--allowedTools',*own,'Bash(git apply)'],[*OWN,*OFF,'--allowedTools',*[f'Bash(git {x}:*)' for x in ('diff','log','show')],*own]]
        # Cancelling stops a check and leaves nothing behind.
        until(lambda:pid.exists() and pid.read_text().strip())
        assert states(halt)==['running']
        goal(action='cancel',id=halt,n=1)
        until(lambda:not alive(int(pid.read_text())))
        swept(top['stop'],data,halt)
        # Unfinished work is kept, and lands if the human accepts it.
        settle(part,'failed')
        until(lambda:'half.txt' in api('goal-diff',id=part,n=1)['stat'])
        goal(action='accept',id=part,n=1)
        settle(part,'done')
        assert git(top['part'],'show',f'tyrant/{part}:half.txt')=='half'
        swept(top['part'],data,part)
        # The human merges, once their checkout is ready for it.
        t=top['ten']
        merge=lambda expected=200:goal(expected,action='merge',id=ten)
        folder=(t/'app').resolve()
        (t/'app/line.txt').write_text('mine\n')
        assert merge(400)['error']==f'Commit or stash your own changes in {folder} first.'
        git(t,'checkout','-q','app/line.txt')
        git(t,'checkout','-q','-b','other')
        assert merge(400)['error']==f'{folder} is on branch other, not main.'
        git(t,'checkout','-q','main')
        assert git(t,'status','--porcelain')=='' and not (t/'app/9.txt').exists()
        merge()
        assert (t/'app/9.txt').read_text()=='file 9\n' and git(t,'status','--porcelain')==''
        assert git(t,'log','-1','--format=%s|%an')=='Ten|Tyrant' and api('goal',id=ten)['changes']['merged']
        assert not inbox(ten) and any(e['kind']=='goal.merged' for e in api('goal',id=ten)['events'])
        until(lambda:not (data/'trees'/ten).exists() and 'tyrant/'+ten in branches(t))
        # More work after the merge starts from the goal branch again.
        goal(action='add-task',id=ten,title='More',brief='[fake:write:more.txt:more]')
        settle(ten,*['done']*11)
        until(lambda:[i['changes']['files'] for i in inbox(ten)]==[11])
        assert not (t/'app/more.txt').exists()
        goal(action='state',id=ten,state='done')
        until(lambda:not (data/'trees'/ten).exists())

def landing(root,data):
    """The server ends during a landing whose check waits for `release`. Everything lands once."""
    top=repository(root,'site')
    # Slow only on top of the other task's work, which is when it runs for a landing.
    log=root/'checks'
    check=f'echo $$ >>{log}; if test -f a.txt && test -f b.txt; then while ! test -f {root}/release; do /bin/sleep .1; done; fi; true'
    with served(root,'--max-agents','64'):
        g=isolated('site','Slow','[fake:write:a.txt:a]','[fake:write:b.txt:b]',check=check)
        until((data/'trees'/(g+'.check')).exists)
        assert sorted(states(g))==['checking','done']
        assert sum(t['landing'] for t in tasks(g))==1
        orphan=int(log.read_text().split()[-1])
        tip=git(top,'rev-parse','tyrant/'+g)
    assert git(top,'rev-parse','tyrant/'+g)==tip and alive(orphan)
    with served(root,'--max-agents','64'):
        until(lambda:len(log.read_text().split())==4)
        assert not alive(orphan) and git(top,'rev-parse','tyrant/'+g)==tip
        (root/'release').touch()
        settle(g,'done','done')
        swept(top,data,g)
        assert git(top,'rev-list','--count','--merges','tyrant/'+g)=='2'
        assert sum(e['kind']=='task.done' for e in api('goal',id=g)['events'])==2
        assert git(top,'ls-tree','--name-only','tyrant/'+g).split()==['a.txt','app','b.txt']
        untroubled(g)

def machines(root,data):
    """Twenty tasks that change files on two other machines, which are clean again afterwards."""
    top=repository(root,'far')
    before=snapshot(top)
    mill,barn=machine(root,'mill'),machine(root,'barn')
    with served(root,'--max-agents','64'):
        for bad in (dict(name=''),dict(name='-oProxyCommand=x'),dict(name='a b'),dict(name='local'),dict(name='x',slots=0),dict(name='x',slots=257)):goal(400,action='add-machine',**bad)
        ok=dict(action='create',title='x',cwd='far',write=True,runners=[on('mill',CODEX)])
        assert goal(400,**ok)['error']=='Unknown machine'
        meet(mill=3,barn=4)
        assert goal(400,action='add-machine',name='mill')['error']=='mill is already in the list.'
        m=known('mill')
        assert (m['slots'],m['agents'],[p['name'] for p in m['profiles']],m['running'],m['lost'])==(3,['Codex','Claude Code'],['default'],0,0)
        assert goal(400,**dict(ok,runners=[dict(on('mill',CLAUDE),profile='/none')]))['error']=='Claude Code is not available on mill'
        assert goal(400,isolate=False,**ok)['error']=='Give each task its own copy to use other machines.'
        assert goal(400,**dict(ok,cwd='.',write=False))['error']=='This folder is not a Git repository with a commit.'
        assert api('folder',cwd='far')['repository'] and not api('folder',cwd='.')['repository'] and not api('folder',cwd='none')['repository']
        g=isolated('far','Far',*[f'[fake:write:{i}.txt:file {i}]' for i in range(20)],folder='/app',maxAgents=20,check='test -f line.txt',runners=[on(m,a) for m in ('mill','barn') for a in (CODEX,CLAUDE)])
        def done():
            assert known('mill')['running']<=3 and known('barn')['running']<=4
            return states(g)==['done']*20
        until(done,60)
        t=tasks(g)
        untroubled(g)
        assert {x['runner']['machine'] for x in t}=={'mill','barn'} and all(x['commit'] and not x['session'] for x in t)
        assert git(top,'ls-tree','--name-only','tyrant/'+g,'app/').split()==sorted([f'app/{i}.txt' for i in range(20)]+['app/line.txt'])
        assert snapshot(top)==before and git(top,'status','--porcelain')==''
        swept(top,data,g)
        # Every agent started once, never more at the same time than there are slots.
        for far,slots in ((mill,3),(barn,4)):assert 0<max(n for _,n,_ in launches(far))<=slots
        assert sorted(title for title,_,_ in launches(mill,barn))==sorted(f'Far {i}' for i in range(1,21))
        assert all(cwd.startswith(str((mill.parent).resolve())) and cwd.endswith('/app') for _,_,cwd in launches(mill,barn))
        assert any(e['text'].endswith(' on mill') for e in api('goal',id=g)['events'])
        assert any((far/'.tyrant/repos'/(g+'.git')).exists() for far in (mill,barn))
        goal(action='state',id=g,state='done')
        for far in (mill,barn):deserted(far)
        # A machine that is paused gets nothing new. One that is removed is gone.
        goal(action='update-machine',name='mill',enabled=False)
        goal(action='remove-machine',name='barn')
        assert [(m['name'],m['state'],m['text']) for m in api('overview')['machines']]==[('mill','off','Paused')]
        g=isolated('far','Off','plain',runners=[on('mill',CODEX)])
        time.sleep(.6)
        v=api('goal',id=g)['goal']
        assert states(g)==['todo'] and (v['waitingFor'],v['waitingUntil'],v['repository'])==('mill',0,True)
        # Nobody else can work on it, so the human has to say how it goes on.
        assert card(g,'stuck')['text']=='No agent can work on this goal: mill is paused.'
        assert command(root,'wait',g,code=2).startswith('No agent can work on this goal.') and 'mill is paused' in command(root,'inbox')
        goal(action='update-machine',name='mill',enabled=True,slots=1)
        assert not inbox(g)
        settle(g,'done')

def strangers(root,data):
    """Machines that do not work, and names that only look like one."""
    machine(root,'mill')
    machine(root,'bare',tyrant=None)
    old=root/'old-tyrant'
    old.write_text('#!/bin/sh\necho \'{"hello":{"protocol":0}}\'\n')
    old.chmod(0o700)
    machine(root,'aged',tyrant=old)
    # A name in the SSH configuration, and a peer with everything it takes.
    (root/'.ssh').mkdir()
    (root/'.ssh/config').write_text('Host prod\n HostName prod.example.com\n')
    machine(root,'studio')
    repository(root,'far')
    (root/'ssh-log').unlink()
    with served(root,'--max-agents','64'):
        for name,want in [('bare',('error','Tyrant is not installed there')),('aged',('error','Update Tyrant there: it speaks an older protocol')),('nowhere',('offline','Cannot connect: ssh: connect to host nowhere port 22: Connection refused'))]:
            goal(action='add-machine',name=name)
            until(lambda:(known(name)['state'],known(name)['text'])==want)
            goal(action='remove-machine',name=name)
        for name in ('studio','prod'):
            assert goal(400,action='create',title='x',cwd='far',runners=[on(name,CODEX)])['error']=='Unknown machine'
        meet(mill=2)
        # Nobody looked up who is signed in, so both may be different accounts.
        assert 'cannot tell yet whether Codex on this computer and on mill' in goal(400,action='create',title='x',cwd='far',runners=[on('mill',CODEX),CODEX])['error']
        g=create('Here',*['plain']*3,cwd='far',runners=[on('mill',CODEX)])
        settle(g,*['done']*3)
        # An agent that vanished there, and one whose folder is gone too, count as failed attempts.
        h=create('Vanish','[fake:slow]','[fake:slow]',cwd='far',runners=[on('mill',CODEX)])
        runs=[root/'machines/mill/.tyrant/runs'/f'{h}-{n}-1' for n in (1,2)]
        until(lambda:all((r/'pid').exists() for r in runs))
        for r in runs:os.killpg(int((r/'wpid').read_text()),signal.SIGKILL)
        shutil.rmtree(runs[1])
        settle(h,'done','done')
        assert [(t['attempts'],t['feedback']) for t in tasks(h)]==[(1,'The agent exited without a report.'),(1,'The agent failed: mill does not know this run any more.')]
        # A peer of the same name provides the transcript of a task that ran there.
        edit(data,"UPDATE tasks SET session=?,runner=json_set(runner,'$.machine','studio') WHERE goal=? AND n=1",[(A,g)])
        edit(data,"UPDATE tasks SET session=?,runner=json_set(runner,'$.machine','mill') WHERE goal=? AND n=2",[(A,g)])
        assert [t['session'] for t in tasks(g)][:2]==['studio:Codex:'+A,''] and api('task',id=g,n=2)['task']['session']==''
    calls=[line.split(' ',1) for line in (root/'ssh-log').read_text().splitlines()]
    assert {name for name,_ in calls}=={'studio','mill','bare','aged','nowhere'}
    assert {command for name,command in calls if name=='studio'}=={'tyrant snapshot'}
    # Nothing connects without control either.
    (root/'ssh-log').unlink()
    with served(root,'--read-only'):
        time.sleep(1)
        assert (known('mill')['state'],known('mill')['text'])==('off','Not connected in read-only mode')
    assert (root/'ssh-log').read_text()=='studio tyrant snapshot\n'

def library(root,data):
    """Agents that the human saved, from the API and the command line."""
    def tyrant(*args,code=0):return command(root,*args,code=code)
    with served(root,'--max-agents','16'):
        assert api('agents')==dict(agents=[]) and tyrant('agents').startswith('No saved agents.')
        ok=dict(action='save-agent',name='Check claims',good='Whether a text is true',how='Look at the source.\nNever guess.',agent='Claude Code',model='opus')
        for bad in [dict(name=''),dict(name='x'*61),dict(name='a\nb'),dict(good=''),dict(good='x'*201),dict(how=' '),dict(how='x'*8001),dict(agent='Gemini'),dict(agent=''),dict(model='--flag'),dict(write='yes')]:
            goal(400,**dict(ok,**bad))
        a=goal(**ok)['agentId']
        b=goal(**dict(ok,name='Cover with tests',agent='',model='',write=True))['agentId']
        assert 'already in the library' in goal(400,**dict(ok,name='CHECK claims'))['error']
        assert goal(**dict(ok,agentId=a,good='Whether a text\u2014any text\u2014is true'))['agentId']==a
        goal(400,**dict(ok,agentId=99,name='New'))
        elsewhere()
        g=json.loads(tyrant('new','Two','--task','Old','--task','New','--as','check claims','--no-review','--json'))['id']
        settle(g,'done','done')
        assert [(t['who'],t['runner']['agent'],t['runner']['model']) for t in tasks(g)]==[('Check claims','Claude Code','opus')]*2
        assert tyrant('add',g,'More','--as','Cover with tests')=='Added #3.'
        settle(g,'done','done','done')
        out=tyrant('agents')
        assert 'Check claims\n    Whether a text' in out and 'Claude Code, opus · read-only · 2 of 2 passed first time' in out and 'any provider · may edit · 1 of 1' in out
        # A spec names how it works, and only there.
        specs=[json.loads((data/'runs'/f'{g}-{n}-1/spec.json').read_text()) if (data/'runs'/f'{g}-{n}-1/spec.json').exists() else None for n in (1,3)]
        assert all(s is None or 'Work like this:\n\nLook at the source.' in s['prompt'] for s in specs)
        each=json.loads(tyrant('new','Many','--each','Read {item}','--items',str(root/'items'),'--as','Check claims','--no-review','--json') if (root/'items').write_text('x\ny\n') else '')['id']
        settle(each,'done','done')
        assert {t['who'] for t in tasks(each)}=={'Check claims'}
        assert tyrant('new','Plan','--as','Check claims',code=1).startswith('--as needs --task or --each.')
        assert tyrant('new','x','--task','y','--as','Nobody',code=1)=='There is no saved agent “Nobody”.'
        assert 'needs Claude Code, which this goal does not use' in tyrant('new','x','--task','y','--as','Check claims','--with','codex',code=1)
        goal(action='remove-agent',agentId=b)
        goal(400,action='remove-agent',agentId=b)
        assert [s['name'] for s in api('agents')['agents']]==['Check claims'] and tasks(g)[2]['who']=='Cover with tests'
    with served(root,'--read-only'):
        assert len(api('agents')['agents'])==1
        goal(400,**dict(ok,name='No'))

def failing(name,count=3):
    """Work of a saved agent that fails the first time, until it is given up."""
    g=create(f'Work of {name}',runners=[CODEX,CLAUDE],tasks=[dict(title=f'Read page {i}',brief='[fake:giveup]',agent=name) for i in range(count)])
    until(lambda:states(g)==['failed']*count+['done'])
    return g
def better(root,data):
    """A saved agent whose work fails gets better instructions, if the human wants them."""
    def tyrant(*args,code=0):return command(root,*args,code=code)
    def proposals():return [i for i in api('overview')['inbox'] if i['kind']=='better']
    with served(root,'--max-agents','16'):
        how='Look at the source.\nNever guess.'
        a=goal(action='save-agent',name='Check claims',good='Whether a text is true',how=how)['agentId']
        g=failing('Check claims')
        t=api('task',id=g,n=4)['task']
        assert (t['kind'],t['title'])==('improve','Improve \u201cCheck claims\u201d') and '3 of its last 3 tasks' in t['brief']
        [card]=proposals()
        assert card['was']==how and card['how'].startswith('Look at the source, and say where.')
        out=tyrant('inbox')
        assert 'Saved agent  Check claims' in out and 'Its tasks keep failing the first time. It guessed' in out
        assert api('agents')['agents'][0]['how']==how
        goal(action='use-draft',draft=card['draft'])
        goal(400,action='use-draft',draft=card['draft'])
        goal(400,action='keep-agent')
        [now]=api('agents')['agents']
        assert now['how']==card['how'] and now['fresh']==0 and now['before']==dict(fresh=3,passed=0) and not proposals()
        g=create('Better',runners=[CLAUDE],tasks=[dict(title='Read',brief='plain',agent='Check claims')])
        settle(g,'done')
        assert '1 of 1 passed first time \u00b7 before the last change 0 of 3' in tyrant('agents')
        goal(action='restore-agent',agentId=a)
        assert api('agents')['agents'][0]['how']==how
        failing('Check claims')
        goal(action='keep-agent',draft=proposals()[0]['draft'])
        assert not proposals() and api('agents')['agents'][0]['how']==how

def kept(root,data):
    """Goals that are kept alive: a command that fails starts work, and the human merges it."""
    def tyrant(*args,code=0):return command(root,*args,code=code)
    def watch(g):return api('goal',id=g)['goal']['watch']
    def seen(g,state):return until(lambda:watch(g)['state']==state and watch(g))
    def look(g):edit(data,'UPDATE watches SET next=0 WHERE goal=?',[(g,)])
    top=repository(root,'live')
    runs=root/'looks'
    probe=f'pwd >>{runs}; test -f good.txt || {{ echo no good; exit 4; }}'
    with served(root,'--max-agents','16'):
        every=dict(minutes=60,aims=[dict(text='[fake:write:good.txt:yes]',command=probe)])
        for bad in [dict(minutes=-1),dict(minutes=5,aims=[dict(text='x')]),dict(aims=[]),dict(task='x'),dict(aims=[{}]),dict(aims=[dict(command='x'*2001)]),dict(aims=[dict(command='x',taste=True)]),dict(aims=[dict(text='x',taste=True)])]:
            goal(400,action='create',title='Bad',cwd='live',runners=[CODEX],watch=dict(every,**bad))
        before=snapshot(top)
        g=isolated('live','Stay good',watch=every)
        seen(g,'doubt')
        assert states(g)==[] and not inbox(g)
        look(g)
        settle(g,'done')
        t=api('task',id=g,n=1)['task']
        assert t['title'].startswith('Reach: ') and '> Exit 4. no good' in t['brief'] and '    pwd >>' in t['brief']
        # The work waits for the human, and nobody looks meanwhile.
        seen(g,'merge')
        assert snapshot(top)==before and [i['kind'] for i in inbox(g)]==['finished']
        count=len(runs.read_text().split())
        look(g)
        until(lambda:watch(g)['next']>0)
        assert len(runs.read_text().split())==count==3 and set(runs.read_text().split())=={str((data/'trees').resolve()/g)}
        goal(action='merge',id=g)
        seen(g,'holds')
        assert not inbox(g) and (top/'good.txt').exists()
        assert git(top,'rev-parse','main')==git(top,'rev-parse','tyrant/'+g)
        # New commits of the human are what has to hold next, and where new work begins.
        git(top,'rm','-q','good.txt')
        (top/'mine.txt').write_text('mine')
        git(top,'add','mine.txt')
        git(top,'commit','-q','-m','Mine')
        look(g)
        seen(g,'doubt')
        look(g)
        settle(g,'done','done')
        seen(g,'merge')
        assert git(top,'ls-tree','--name-only','tyrant/'+g).split()==['app','good.txt','mine.txt']
        assert tasks(g)[1]['after'] in ([],[1])
        # A merge outside of Tyrant counts as well.
        git(top,'merge','-q','tyrant/'+g)
        look(g)
        seen(g,'holds')
        untroubled(g)
        assert [e['text'] for e in api('goal',id=g)['events'] if e['kind']=='watch.holds']==['All aims are met again']*2
        goal(action='state',id=g,state='done')
        until(lambda:[p.name for p in (data/'trees').glob(g+'*') if p.is_dir()]==[])
        look(g)
        time.sleep(1.5)
        assert watch(g)['next']==0

        # Work that does not help ends with the human, from the command line here.
        h=json.loads(tyrant('new','Never good','--test','echo bad; exit 1','--every','1m','--with','codex','--json'))['id']
        seen(h,'doubt')
        look(h)
        settle(h,'done')
        until(lambda:watch(h)['state']=='doubt' and watch(h)['next']>0)
        until(lambda:edit(data,'UPDATE watches SET next=0 WHERE goal=?',[(h,)]) or watch(h)['state']=='stuck')
        assert states(h)==['done'] and inbox(h)[0]['kind']=='watch' and inbox(h)[0]['rounds']==1
        assert 'Not met after 1 try. echo bad; exit 1: Exit 1. bad' in tyrant('inbox') and f'aims {h} --now' in tyrant('inbox')
        assert 'could not meet every aim' in tyrant('wait',h,code=2)
        assert tyrant('aims',h,'--now','--yes')=='Testing it now.'
        settle(h,'done','done')
        assert tyrant('aims',h,'--test','true','--yes')=='Saved.'
        seen(h,'holds')
        assert all(s in tyrant('show',h) for s in ('all aims met','Has to pass: true','✓ 1. passes: true','Tested again, every 1m'))
        assert tyrant('wait',h).startswith('Nothing to do now. The goal is kept alive.')
        assert tyrant('aims',h,'--every','never','--yes')=='Saved.'
        seen(h,'holds')
        assert watch(h)['minutes']==0 and [i['kind'] for i in inbox(h)]==['finished']
        assert tyrant('wait',h).startswith('Finished.')

        # Without a command an agent looks. Agents themselves cannot set this up.
        a=create('Read along',watch=dict(minutes=15,task='Read the news'))
        settle(a,'done')
        look(a)
        settle(a,'done','done')
        assert [t['title'] for t in tasks(a)]==['Read the news']*2 and not inbox(a)
        assert 'Only the human can keep a goal alive' in tyrant('new','x','--repeat','y','--agent',code=1)
        goal(400,action='create',title='Mine',cwd='live',runners=[CODEX],suggested=True,watch=every)

        # A branch that is gone is said, not guessed.
        b=isolated('live','Follow',watch=dict(minutes=60,aims=[dict(command='true')]))
        seen(b,'holds')
        git(top,'branch','-m','main','trunk')
        look(b)
        assert 'The branch main is missing' in seen(b,'stuck')['text']
        git(top,'branch','-m','trunk','main')
        look(b)
        seen(b,'holds')
        assert not inbox(b)

def aimed(root,data):
    """Aims that a command, an agent and the human verify, and a vision whose goals agents find."""
    def tyrant(*args,code=0):return command(root,*args,code=code)
    def watch(g):return api('goal',id=g)['goal']['watch']
    def seen(g,state):return until(lambda:watch(g)['state']==state and watch(g))
    top=repository(root,'shop')
    (root/'files.json').write_text(json.dumps({f'Make {n}.txt':{f'{n}.txt':n} for n in ('fast','clear')}))
    with served(root,'--max-agents','16'):
        # What only the human can judge comes last, and the work is merged after that.
        aims=[dict(text='It has a page [fake:write:page.txt:hi][fake:needs:page.txt]'),dict(command='test -d app'),dict(text='It looks calm [fake:write:calm.txt:yes]',taste=True)]
        g=isolated('shop','Nice page','Start',watch=dict(aims=aims))
        w=seen(g,'ask')
        assert [t['kind'] for t in tasks(g)]==['work','judge','work','judge'] and [(r['aim'],r['met'],r['text']) for r in w['results']]==[(0,True,'Saw page.txt'),(1,True,'')]
        card,=inbox(g)
        assert card['kind']=='taste' and [a['aim'] for a in card['asks']]==[2] and card['changes']['files']==1
        assert 'Your judgment' in tyrant('inbox') and '· 3. It looks calm' in tyrant('show',g) and '(you judge)' in tyrant('show',g)
        assert 'Only the human can judge' in tyrant('wait',g,code=2)
        assert tyrant('confirm',g,'--agent',code=1)=="Only the human can do this. It is waiting in Tyrant's inbox."
        assert tyrant('confirm',g,'--missing','3: Less red','--yes')=='Agents work on it.'
        until(lambda:len(tasks(g))==6 and watch(g)['state']=='ask')
        assert 'says what is missing:\n\nLess red' in api('task',id=g,n=5)['task']['brief']
        assert tyrant('confirm',g,'--yes')=='Confirmed.'
        assert seen(g,'merge')['tested'] if 'tested' in watch(g) else seen(g,'merge')
        assert [i['kind'] for i in inbox(g)]==['finished'] and not (top/'page.txt').exists()
        goal(action='merge',id=g)
        # It was tested, so the merge ends it without another look.
        seen(g,'holds')
        assert len(tasks(g))==6 and (top/'calm.txt').exists() and not inbox(g)
        goal(400,action='confirm',id=g)

        # What is about something live is tested once it is merged.
        h=isolated('shop','Live','[fake:write:live.txt:x]',watch=dict(aims=[dict(command=f'test -f {top}/live.txt',live=True)]))
        seen(h,'merge')
        assert states(h)==['done'] and inbox(h)[0]['kind']=='finished'
        goal(action='merge',id=h)
        assert seen(h,'holds')['results'][0]['met']

        # A vision finds its goals, one after another, and starts none by itself.
        v=json.loads(tyrant('vision','A shop people love','--brief','For everyone','--aim','It is fast [fake:needs:fast.txt]','--aim','It is clear [fake:needs:clear.txt]','--cwd','shop','--with','codex','--yes','--json'))['id']
        found=until(lambda:[i for i in api('overview')['suggested'] if i['vision']==v])
        assert sorted(i['goalTitle'] for i in found)==['Make clear.txt','Make fast.txt'] and found[0]['labels']==['files'] and [t['kind'] for t in tasks(v)]==['judge','discover']
        assert 'vision' in tyrant('list') and '[files]' in tyrant('list','--vision',v) and not any('Nice' in l for l in tyrant('list','--label','Files').splitlines())
        fast,clear=[next(i['goal'] for i in found if i['goalTitle']==f'Make {n}.txt') for n in ('fast','clear')]
        assert 'Has to pass: test -f fast.txt' in tyrant('show',fast)
        goal(action='discard',id=clear)
        goal(action='state',id=fast,state='active')
        seen(fast,'merge')
        assert 'It is fast' not in api('task',id=fast,n=1)['task']['brief']
        assert len(tasks(v))==2
        goal(action='merge',id=fast)
        # One goal is reached, so it is worth looking on. The one that was discarded does not come back.
        w=seen(v,'stuck')
        assert [t['kind'] for t in tasks(v)]==['judge','discover']*2 and [r['met'] for r in w['results']]==[True,False] and 'No agent found another goal' in w['text']
        mine=create('Mine','[fake:write:clear.txt:x]',cwd='shop',write=True,isolate=False,vision=v,labels=['Own','own','files'],watch=dict(aims=[dict(command='test -f clear.txt')]))
        assert api('goal',id=mine)['goal']['labels']==['Own','files']
        seen(v,'holds')
        assert [i['kind'] for i in inbox(v)]==['finished']
        other=elsewhere()
        assert tyrant('label',mine,'later','--yes')=='Saved.' and tyrant('move',mine,other,'--yes')=='Saved.'
        m=api('goal',id=mine)['goal']
        assert (m['labels'],m['vision'])==(['later'],other)
        # Every goal leads to a vision, and with more than one nothing is guessed.
        assert 'ID VISION' in tyrant('move',mine,'--yes',code=1)
        assert tyrant('folder',other,'shop/app','--yes')=='Saved.' and api('goal',id=other)['goal']['cwd'].endswith('/shop/app')
        assert 'within the configured workspace' in tyrant('folder',other,str(root),'--yes',code=1)
        assert goal(400,action='update',id=mine,vision='')['error']=='Choose the vision that this goal leads to'
        lost=tyrant('new','Lost','--cwd','shop',code=1)
        assert '--vision ID' in lost and v in lost and other in lost,lost
        assert json.loads(tyrant('new','Found','--cwd','shop','--vision',v[:6],'--task','plain','--json'))['id']
        assert 'Only the human has visions' in tyrant('vision','x','--aim','y','--agent',code=1)
        goal(400,action='create',title='No aims',cwd='shop',runners=[CODEX],vision='')
        goal(400,action='create',title='With work',cwd='shop',runners=[CODEX],vision='',watch=dict(aims=[dict(text='x')]),write=True)

def improved(width,root):
    """Two proposals for saved agents, for the browser check."""
    for name in ('Check claims','Find the cause'):
        goal(action='save-agent',name=name,good='Whether a text is true',how='Look at the source.\nNever guess.')
        failing(name)
    return dict(ids={})
def living(width,root):
    """Goals that are kept alive, in the states that the page has for them, for the browser check."""
    data=root/'.tyrant'
    repository(root,'live'+width)
    def seen(g,state):until(lambda:api('goal',id=g)['goal']['watch']['state']==state)
    def look(g):edit(data,'UPDATE watches SET next=0 WHERE goal=?',[(g,)])
    good=create(f'Backups are recent {width}',watch=dict(minutes=360,aims=[dict(command='echo fine')]))
    seen(good,'holds')
    bad=create(f'The site answers {width}',watch=dict(minutes=60,aims=[dict(command='echo "curl: (22) The requested URL returned error: 502"; exit 22')]))
    for _ in range(4):
        until(lambda:api('goal',id=bad)['goal']['watch']['next']>0 and all(s=='done' for s in states(bad)))
        look(bad)
        if api('goal',id=bad)['goal']['watch']['state']=='stuck':break
    until(lambda:look(bad) or api('goal',id=bad)['goal']['watch']['state']=='stuck')
    merge=isolated('live'+width,f'The tests pass {width}',watch=dict(minutes=15,aims=[dict(text='[fake:write:good.txt:yes]',command='test -f good.txt')]))
    until(lambda:states(merge) or look(merge))
    seen(merge,'merge')
    return dict(ids=dict(good=good,bad=bad,merge=merge),folder='live'+width)

def envisioned(width,root):
    """A vision with goals in all states, and a goal that waits for the human's taste."""
    repository(root,'shop'+width)
    place=dict(cwd='shop'+width)
    v=create(f'A shop that people love {width}',vision='',brief='Small shops should be able to sell without a manual.',tasks=[],watch=dict(aims=[dict(text='A new owner sells something within ten minutes [fake:needs:sell.txt]'),dict(text='The checks pass',command='test -d app'),dict(text='It feels friendly',taste=True)]),**place)
    until(lambda:any(i['vision']==v for i in api('overview')['suggested']))
    done=create(f'Write the guide {width}','plain',vision=v,labels=['first use'],**place)
    settle(done,'done')
    goal(action='state',id=done,state='done')
    create(f'Load in a second {width}','[fake:sleep:900]',vision=v,labels=['speed','mobile'],watch=dict(aims=[dict(text='The start page loads in a second',command='test -f speed')]),**place)
    taste=create(f'Calm colours {width}','plain',vision=v,labels=['first use'],watch=dict(aims=[dict(text='The contrast is readable [fake:needs:app/line.txt]'),dict(text='The colours are calm',taste=True),dict(text='The icons fit together',taste=True)]),**place)
    until(lambda:any(i['kind']=='taste' for i in inbox(taste)))
    return dict(ids=dict(vision=v,taste=taste),folder='shop'+width)

def reading(root,data):
    """Reading on another machine, and an account at its limit there."""
    look=repository(root,'look')
    mill,barn=machine(root,'mill'),machine(root,'barn')
    (machine(root,'loan')/'account').write_text('loan')
    with served(root,'--max-agents','64',live=True):
        meet(mill=4,barn=4,loan=4)
        # The last commit from when the goal began, in a folder of that machine.
        (look/'app/line.txt').write_text('not committed\n')
        g=create('Read','[fake:read:line.txt]',cwd='look/app',runners=[on('mill',CODEX)])
        settle(g,'done')
        assert tasks(g)[0]['result']=='Finished: Read 1: one' and branches(look)==['main','tyrant/'+g]
        assert launches(mill)[0][2]==str((mill/'.tyrant/trees').resolve()/(g+'-1-1')/'app')
        # Codex there is asked for its limits.
        until(lambda:[(a['machine'],[w['left'] for w in a['windows']]) for a in api('overview')['accounts'] if a['agent']=='Codex' and a['machine']]==[('mill',[75,40])])
        goal(action='state',id=g,state='done')
        until(lambda:branches(look)==['main'])
        deserted(mill)
        # One account per provider, also across machines.
        both=dict(action='create',title='Both',cwd='look',maxAgents=4,tasks=[dict(title=str(i),brief='[fake:sleep:1]') for i in range(4)])
        until(lambda:len([s for s in api('overview')['signed'] if not s['machine']])==3)
        assert goal(400,**both,runners=[on('mill',CLAUDE),on('loan',CLAUDE)])['error']=='Claude Code on mill and on loan are signed in to different accounts. Choose one.'
        g=goal(**both,runners=[CODEX,on('mill',CODEX)])['id']
        settle(g,*['done']*4)
        goal(400,action='update',id=g,runners=[CLAUDE,on('loan',CLAUDE)])
        goal(action='update',id=g,runners=[CLAUDE,on('mill',CLAUDE)])
        # The limit of an account on one machine leaves the same agent on another one alone.
        (mill/'limited').touch()
        g=create('Limited',*['plain']*4,cwd='look',runners=[on('mill',CLAUDE),on('barn',CLAUDE)])
        settle(g,*['done']*4)
        assert {(t['runner']['machine'],t['attempts']) for t in tasks(g)}=={('barn',0)}
        a={a['machine']:a for a in api('overview')['accounts'] if a['agent']=='Claude Code'}
        assert a['mill']['hold']>time.time()*1000 and not a['mill']['usable'] and a['barn']['usable'] and a['barn']['hold']==0
        assert any(e['text']=='Claude Code on mill reached its limit' for e in api('goal',id=g)['events'])

def reviewing(root,data):
    """Plans, reviews and later attempts on another machine than the work."""
    top=repository(root,'seen')
    mill,barn=machine(root,'mill'),machine(root,'barn')
    with served(root,'--max-agents','64'):
        meet(mill=4,barn=4)
        near,both=[isolated('seen',title,'[fake:write:'+title+'.txt:look here]',folder='/app',review=True,runners=[on('mill',CLAUDE),other]) for title,other in [('Near',CODEX),('Both',on('barn',CODEX))]]
        plan=isolated('seen','Plan',plan=True,brief='[fake:plan]',runners=[on('barn',CLAUDE)])
        # An attempt that fails leaves its files on a branch that the next one can read there.
        half=isolated('seen','Half','[fake:write:half.txt:half][fake:fail]',runners=[on('barn',CODEX)])
        settle(plan,'done','proposed','proposed','proposed')
        for g,title,where in [(near,'Near',''),(both,'Both','barn')]:
            settle(g,'done','done')
            assert [t['runner'].get('machine') for t in tasks(g)]==[where,'mill']
            r,=[r for r in map(json.loads,(mill/'reviews').read_text().splitlines()) if '# Goal: '+title in r['prompt']]
            assert f'git diff tyrant/{g}...HEAD' in r['prompt'] and '+look here' in r['prompt'] and r['cwd'].endswith(g+'-2-1/app')
            args,=[r['args'] for r in map(json.loads,(mill/'argv').read_text().splitlines()) if g in r['cwd']]
            assert args==[*OWN,*OFF,'--allowedTools',*[f'Bash(git {x}:*)' for x in ('diff','log','show')]]
            assert git(top,'show',f'tyrant/{g}:app/{title}.txt')=='look here'
        settle(half,'failed')
        assert 'half.txt' in api('goal-diff',id=half,n=1)['stat']
        assert f'tyrant/{half}-1-2' in git(barn/'.tyrant/repos'/(half+'.git'),'for-each-ref','--format=%(refname:short)').split()

def contact(root,data):
    """The connection breaks while agents work. They go on, and none starts twice."""
    top=repository(root,'far')
    mill=machine(root,'mill')
    down=root/'ssh-down-mill'
    with served(root,'--max-agents','64'):
        meet(mill=6)
        g=isolated('far','Cut',*[f'[fake:sleep:2][fake:write:{i}.txt:{i}]' for i in range(4)],runners=[on('mill',CODEX),on('mill',CLAUDE)])
        h=create('Stop','[fake:sleep:300]',cwd='far',runners=[on('mill',CLAUDE)])
        until(lambda:len(launches(mill))==5)
        pid=int((mill/'.tyrant/runs'/(h+'-1-1')/'pid').read_text())
        down.touch()
        m=until(lambda:next((m for m in [known('mill')] if m['state']=='offline'),None))
        assert time.time()*1000-9000<m['lost']<=time.time()*1000 and m['running']==5
        goal(action='cancel',id=h,n=1)
        goal(action='add-task',id=h,title='Later',brief='')
        assert states(h)==['cancelled','todo'] and alive(pid)
        assert goal(400,action='remove-machine',name='mill')['error'].startswith('Tasks still run on mill.')
        time.sleep(3)
        # They are finished there by now, but nobody here can know.
        assert states(g)==['running']*4 and alive(pid) and api('goal',id=h)['goal']['waitingFor']=='mill'
        down.unlink()
        settle(g,*['done']*4)
        settle(h,'cancelled','done')
        until(lambda:not alive(pid))
        assert all(t['attempts']==0 and t['commit'] for t in tasks(g)) and known('mill')['lost']==0
        assert sorted(title for title,_,_ in launches(mill))==['Cut 1','Cut 2','Cut 3','Cut 4','Later','Stop 1']
        for id_ in (g,h):goal(action='state',id=id_,state='done')
        deserted(mill)

def resumed(root,data):
    """The server ends while agents work on another machine, and while one there has to be stopped."""
    top=repository(root,'far')
    mill=machine(root,'mill')
    down=root/'ssh-down-mill'
    with served(root,'--max-agents','64'):
        meet(mill=6)
        g=isolated('far','Go',*[f'[fake:sleep:2][fake:write:{i}.txt:{i}]' for i in range(3)],runners=[on('mill',CODEX),on('mill',CLAUDE)])
        h=create('Stop','[fake:sleep:300]',cwd='far',runners=[on('mill',CODEX)])
        until(lambda:len(launches(mill))==4)
        pid=int((mill/'.tyrant/runs'/(h+'-1-1')/'pid').read_text())
        down.touch()
        until(lambda:known('mill')['state']=='offline')
        goal(action='cancel',id=h,n=1)
    assert alive(pid)
    down.unlink()
    with served(root,'--max-agents','64'):
        settle(g,*['done']*3)
        until(lambda:not alive(pid))
        assert all(t['attempts']==0 for t in tasks(g)) and len(launches(mill))==4
        goal(action='state',id=h,state='done')
        swept(top,data,g)

def card(id_,kind):
    """The only card of this kind about a goal."""
    found=[i for i in inbox(id_) if i['kind']==kind]
    assert len(found)==1,found
    return found[0]
def attention(root,data):
    """The same matter reaches the human once, and some goals settle small things by themselves."""
    with served(root,'--max-agents','64'):
        for bad in (dict(mode='yes'),dict(mode=True),dict(budget=0),dict(budget=10001)):
            goal(400,action='create',title='x',cwd='.',runners=[CODEX],**bad)
        # Sixty tasks ask the same. One answer is enough, now and for later tasks.
        g=create('Region',*['[fake:ask]']*60,maxAgents=64)
        until(lambda:states(g)==['asking']*60)
        i=card(g,'ask')
        v=api('overview')
        assert (v['inboxTotal'],v['inboxTasks'],i['count'],sorted(i['tasks']))==(1,60,60,[*range(1,61)])
        assert goal(400,action='answer',id=g,n=i['task'],all=True,key='other',answer='eu')['error']=='Task changed. Reload the goal.'
        assert goal(action='answer',id=g,n=i['task'],all=True,key=i['key'],answer='eu')==dict(done=60,skipped=0)
        settle(g,*['done']*60)
        assert [n['text'] for n in api('goal',id=g)['notes'] if n['text'].startswith('Decision:')]==['Decision: Which region? → eu']
        goal(action='add-task',id=g,title='Later',brief='[fake:ask]')
        settle(g,*['done']*61)
        v=api('goal',id=g)
        assert v['tasks'][60]['result']=='Region: eu' and any((e['task'],e['kind'],e['text'])==(61,'task.answered','Same answer as before: eu') for e in v['events'])
        # A goal that decides by itself finishes, and says what it assumed.
        g=create('Alone','[fake:ask]',mode='decide')
        settle(g,'done')
        v=api('goal',id=g)
        assert v['goal']['assumptions']==1 and [a['text'] for a in v['assumed']]==['Assumption: Alone 1 is about the region eu']
        assert next(x for x in api('overview')['goals'] if x['id']==g)['assumptions']==1
        goal(action='seen-assumptions',id=g)
        goal(action='add-task',id=g,title='Correct: eu',brief='Use us.',rule='Always use us')
        settle(g,'done','done')
        assert api('goal',id=g)['goal']['assumptions']==0
        spec=json.loads((data/'runs'/(g+'-2-1')/'spec.json').read_text())
        assert '\n- Decision: Always use us\n' in spec['prompt'] and 'Task 1: Assumption: Alone 1' in spec['prompt'] and 'The human is not available. If something' in spec['prompt']
        # Work that keeps growing stops at the limit, and goes on when the human raises it.
        g=create('Grow','[fake:grow]',mode='start',budget=15)
        until(lambda:states(g).count('done')==15)
        time.sleep(1.2)
        now=states(g)
        assert (now.count('done'),now.count('proposed'),len(now))==(15,16,31)
        i=card(g,'budget')
        assert (i['count'],i['budget'],i['used'])==(16,15,15) and len(inbox(g))==1
        goal(action='update',id=g,budget=20)
        until(lambda:states(g).count('done')==20)
        assert goal(action='cancel',id=g,ns=[t['n'] for t in tasks(g) if t['state']=='proposed'])['done']==21
        # A plan that starts at once.
        g=create('Plan',plan=True,brief='[fake:plan]',mode='start')
        settle(g,*['done']*4)
        assert not any(e['kind']=='plan.approved' for e in api('goal',id=g)['events'])
        # Finished goals share a card.
        v=api('overview')
        many,=v['inbox']
        assert (many['kind'],many['count'],v['inboxTotal'],v['inboxTasks'])==('finished-many',4,1,4)
        goal(action='add-task',id=g,title='Wait',brief='[fake:sleep:60]')
        assert goal(action='finish',ids=many['ids'])==dict(done=3,skipped=1,unlanded=0)
        assert not api('overview')['inbox'] and goal(400,action='finish',ids=many['ids'])['error']=='Task changed. Reload the goal.'

def alike(root,data):
    """Thirty tasks fail with messages that differ only in a number."""
    with served(root,'--max-agents','64'):
        g=create('Ports',*['[fake:error:Port {n} is taken by /usr/bin/x{n}]']*30,maxAgents=64)
        until(lambda:states(g)==['failed']*30)
        assert len({t['feedback'] for t in tasks(g)})>1
        i=card(g,'failed')
        assert (i['count'],i['attempts'],api('overview')['inboxTotal'])==(30,3,1)
        goal(action='state',id=g,state='paused')
        assert goal(action='retry',id=g,ns=i['tasks'][:10])==dict(done=10,skipped=0)
        assert goal(action='retry',id=g,n=i['tasks'][-1],all=True)==dict(done=20,skipped=0)
        assert states(g)==['todo']*30 and all(t['attempts']==0 for t in tasks(g)) and not inbox(g)

def crowd(root,data):
    """A goal of a thousand tasks, half of which ask one of five questions."""
    with served(root,'--max-agents','64'):
        g=create('Crowd','plain')
        settle(g,'done')
        goal(action='state',id=g,state='paused')
        rows=[(g,n,f'Task {n}','','work','asking' if n%2 else 'todo',f'Which  region for part {n%10}?',json.dumps([n-1] if n%2==0 else []),n) for n in range(2,1002)]
        edit(data,'INSERT INTO tasks(goal,n,title,brief,kind,state,question,"after",updated,created) VALUES(?,?,?,?,?,?,?,?,?,1)',rows)
        took=[]
        for _ in range(5):
            at=time.monotonic()
            v=api('overview')
            took.append((time.monotonic()-at)*1000)
        assert (len(v['inbox']),v['inboxTotal'],v['inboxTasks'])==(5,5,500) and all((i['count'],len(i['tasks']))==(100,100) for i in v['inbox']) and sum(i['waiting'] for i in v['inbox'])==499
        assert max(took)<300,took
        print(f'Inbox: 500 questions on 5 cards, overview in {max(took):.1f} ms')

def command(root,*args,code=0,cwd=None,stdin='',**env):
    """`tyrant goal` without a terminal. What an agent has in its environment is in `env`."""
    p=subprocess.run([str(BIN),'goal',*args],cwd=cwd or root/'workspace',env=dict(HOME=str(root),PATH=str(root),**env),input=stdin,capture_output=True,text=True,timeout=60)
    assert p.returncode==code and '\x1b' not in p.stdout,(args,p.returncode,p.stdout,p.stderr)
    return (p.stderr if code==1 else p.stdout).strip()
def cli(root,data):
    """Goals from a terminal, by the human and by agents."""
    decides=('answer','approve','retry','cancel','pause','resume','done','merge')
    def tyrant(*args,**options):
        # There is no terminal here, so the human says so.
        sure=args and args[0] in decides or args[:2] in (('rules','add'),('rules','remove'))
        return command(root,*args,*(['--yes'] if sure else []),**options)
    down='Tyrant is not running. Start it with: tyrant serve'
    human="Only the human can do this. It is waiting in Tyrant's inbox."
    file=data/'server.json'
    top=repository(root,'site')
    folders=[root/'workspace'/n for n in ('old','new')]
    for f in folders:f.mkdir()
    # The newest one is outside of the workspace, and one is gone.
    for i,(f,day) in enumerate([(folders[0],'2026-11-01'),(folders[1],'2026-11-03'),(folders[0],'2026-11-02'),(root/'workspace/gone','2026-11-04'),(root,'2026-11-05')]):
        id_=f'44444444-4444-4444-8444-44444444444{i}'
        rows=[dict(type='session_meta',payload=dict(id=id_,cwd=str(f))),dict(type='response_item',payload=dict(type='message',role='user',content='Look around'))]
        (root/'.codex/sessions'/f'rollout-{id_}.jsonl').write_text(''.join(json.dumps(dict(r,timestamp=day+'T10:00:00Z'))+'\n' for r in rows))
    assert tyrant('list',code=1)==down
    assert 'tyrant goal new TITLE' in tyrant() and len(tyrant('help-agent').splitlines())<=40
    # A file that was left behind by a server that was killed.
    data.mkdir()
    file.write_text(json.dumps(dict(url='http://127.0.0.1:9',token='x',pid=1)))
    file.chmod(0o644)
    assert tyrant('list',code=1)==down
    with served(root,'--max-agents','64'):
        told=json.loads(file.read_text())
        assert file.stat().st_mode&0o777==0o600 and told['url']==base and told['token']==token and alive(told['pid']) and not (data/'server.json.tmp').exists()
        until(lambda:api('folders')['folders']==[str(f.resolve()) for f in reversed(folders)])
        assert tyrant('list')=='No goals.' and tyrant('inbox')=='Nothing needs you.'
        assert 'Create one first: tyrant goal vision' in tyrant('new','Early',code=1)
        elsewhere()
        # Everything about one goal, in a copy of the repository per task.
        big='x'*14000
        out=tyrant('new','Ship it','--edit','--check','test -d app','--brief','-','--task','First\n[fake:write:a.txt:hello]','--task',f'Second\n[fake:write:b.txt:{big}]','--task',f'Third\n[fake:write:c.txt:{big}]','--task',f'Fourth\n[fake:write:d.txt:{big}]','--no-review','--wait',cwd=top,stdin='Do it well')
        g=out.split()[0]
        assert out.splitlines()[0]==f'{g}  {base}/#/goal/{g}' and 'Finished.' in out and 'Done (4)' in out and '4 of 4 done' in out
        v=api('goal',id=g)['goal']
        assert (v['brief'],v['cwd'],v['isolate'],v['review'],v['state'],v['maxAgents'],v['budget'],[(r['agent'],r['profile']) for r in v['runners']])==('Do it well',str(top.resolve()),True,False,'active',4,200,[('Codex',''),('Claude Code','')])
        assert 'a.txt' not in tyrant('show',g[:5]) and '#1  First: Finished: First' in tyrant('show',g[:5])
        out=tyrant('task',g,'1')
        assert out.startswith('#1 First\nwork · done · ') and 'Brief\n[fake:write:a.txt:hello]' in out and 'Result\nFinished: First' in out
        assert '+hello' in tyrant('diff',g,'1') and 'b.txt' not in tyrant('diff',g,'1')
        # A long answer arrives whole.
        assert big in tyrant('diff',g) and len(json.loads(tyrant('diff',g,'--json'))['diff'])>42000
        assert tyrant('task',g,'9',code=1)=='Unknown task' and tyrant('show','zz',code=1).startswith('There is no goal zz.')
        assert json.loads(tyrant('show',g,'--json'))['goal']['id']==g and json.loads(tyrant('list','--json'))['goals'][0]['id']==g
        for args in (['answer',g,'1','x'],['approve',g],['retry',g],['cancel',g,'1'],['pause',g],['resume',g],['done',g],['merge',g],['rules','add','x'],['rules','remove','1']):
            assert command(root,*args,code=1)=='Run this in a terminal, or add --yes.'
        assert not (top/'a.txt').exists() and api('goal',id=g)['goal']['state']=='active' and not api('rules')['rules']
        # In a terminal nothing is needed.
        ours,theirs=os.openpty()
        p=subprocess.run([str(BIN),'goal','pause',g],env=dict(HOME=str(root),PATH=str(root)),stdin=theirs,capture_output=True,text=True,timeout=60)
        for end in (ours,theirs):os.close(end)
        assert p.returncode==0 and api('goal',id=g)['goal']['state']=='paused',p
        tyrant('resume',g)
        assert 'tyrant goal merge '+g in tyrant('inbox')
        assert tyrant('merge',g)=='Merged into main.' and (top/'a.txt').read_text()=='hello\n'
        lost=tyrant('new','Lost','--edit','--task','Half\n[fake:write:h.txt:h][fake:fail]','--no-review','--trust-project','--with','codex','--wait',code=2,cwd=top).split()[0]
        assert api('goal',id=lost)['goal']['trust']
        assert tyrant('done',lost,code=1)=='1 task has work that did not land. Add --discard to delete it.'
        assert tyrant('done',lost,'--discard')=='Done.'
        assert tyrant('done',g)=='Done.' and g not in tyrant('list') and g in tyrant('list','--all')
        # One answer for all that ask the same, as in the inbox.
        g=json.loads(tyrant('new','Ask','--task','[fake:ask]','--task','[fake:ask]','--task','Fail\n[fake:fail]','--with','codex','--with','claude:second','--json'))['id']
        assert api('goal',id=g)['goal']['runners'][1]['profile'].endswith('.claude-second') and api('goal',id=g)['goal']['review']
        for word in ('pause','resume'):tyrant(word,g)
        until(lambda:states(g)[:3]==['asking','asking','failed'])
        out=tyrant('wait',g,code=2)
        assert out.startswith('The human is needed.') and f'tyrant goal answer {g} N TEXT' in out and 'Which region?' in out
        assert f'Question  {g} #1  Ask' in tyrant('inbox') and 'Asked by 2 tasks' in tyrant('inbox')
        assert tyrant('add',g,'After it','--after','1,#2','--brief','Later')=='Added #4.' and tasks(g)[3]['after']==[1,2]
        # An agent decides nothing, whichever it is.
        for env in (dict(CLAUDECODE='1'),dict(CODEX_THREAD_ID=A),dict(CODEX_SANDBOX='seatbelt'),dict(TYRANT_RUN=g+'-1-1'),dict(GEMINI_CLI='1'),dict(OPENCODE='1'),dict(CURSOR_AGENT='1'),dict(AIDER_MODEL='x')):
            for args in (['answer',g,'1','eu'],['approve',g],['retry',g],['cancel',g,'1'],['pause',g],['resume',g],['done',g],['merge',g]):
                assert tyrant(*args,code=1,**env)==human
        # What an agent adds waits for the human. One that works on a task has its report for that.
        assert tyrant('add',g,'By an agent',CLAUDECODE='1')=='Added #5. It waits for the human to approve it.' and states(g)[4]=='proposed'
        assert tyrant('add',g,'From inside',code=1,TYRANT_RUN=g+'-1-1').startswith('Put more work under') and len(tasks(g))==5
        assert tyrant('cancel',g,'5')=='Cancelled.'
        assert tyrant('pause',g,'--agent',code=1)==human and api('goal',id=g)['goal']['state']=='active' and states(g)[:3]==['asking','asking','failed']
        assert 'answer' not in tyrant('show',g,CLAUDECODE='1')
        assert tyrant('answer',g,'2','eu')=='Answered 2 tasks.'
        assert tyrant('cancel',g,'3')=='Cancelled.' and tyrant('retry',g,code=1)=='No task failed.'
        assert tyrant('retry',g,'3')=='1 task will be tried again.' and tyrant('cancel',g,'3')=='Cancelled.'
        tyrant('wait',g,'--timeout','30')
        # The same task for many items, from a file, from stdin and by a pattern.
        out=tyrant('new','Items','--each','Read {item}','--items','-','--files','app/*','--with','codex',cwd=top,stdin='one\n\ntwo\none\nthree\nfour\nfive\n')
        g=out.split()[0]
        assert tyrant('wait',g,code=2).startswith('The human is needed.') and len(tasks(g))==6
        assert 'The first items were tried.' in tyrant('show',g) and 'tried 3 of 6 first' in tyrant('list')
        assert '3 of 6 tried. Continue with the other 3?' in tyrant('inbox') and '#1 Read one: Finished: Read one' in tyrant('inbox') and f'approve {g}' in tyrant('inbox')
        assert tyrant('approve',g,CLAUDECODE='1',code=1)==human
        assert tyrant('approve',g)=='Started the other 3.'
        assert 'Finished.' in tyrant('wait',g) and tasks(g)[5]['title']=='Read app/line.txt'
        (root/'items').write_text('a\nb\n')
        g=tyrant('new','Few','--each','Read it','--items',str(root/'items'),'--all-at-once','--with','codex','--wait').split()[0]
        assert [t['item'] for t in tasks(g)]==['a','b']
        g=tyrant('new','Idea','--each','Read {item}','--items',str(root/'items'),CLAUDECODE='1').split()[0]
        assert card(g,'goal')['count']==2
        goal(action='discard',id=g)
        for args in (['--each','x'],['--items','-'],['--each','x','--files','none/*'],['--each','x','--items','/none'],['--each','x','--items',str(root/'items'),'--task','y']):tyrant('new','x',*args,code=1,cwd=top)
        # Rules are the human's. Agents may read them.
        assert tyrant('rules')=='No rules.' and tyrant('rules','add','Use  tabs')=='Added rule 1.'
        assert tyrant('rules','add','Only here','--folder','.',cwd=top)=='Added rule 2.'
        for args in (['add','x'],['remove','1']):assert tyrant('rules',*args,code=1,CLAUDECODE='1')=='Only the human can change the rules.'
        assert tyrant('rules',CLAUDECODE='1').splitlines()==[f'2  {top.resolve()}  Only here','1  everywhere'.ljust(len(f'2  {top.resolve()}'))+'  Use tabs']
        for n in '12':assert tyrant('rules','remove',n)=='Removed.'
        assert tyrant('rules','remove','1',code=1)=='Unknown rule' and tyrant('rules','drop',code=1).startswith('Usage: ')
        # A plan, and time that runs out.
        g=tyrant('new','Plan','--brief','[fake:plan]','--cwd','..','--cwd','site').split()[0]
        tyrant('wait',g,code=2)
        assert tyrant('approve',g)=='Approved.'
        tyrant('wait',g)
        g=tyrant('new','Slow','--task','[fake:sleep:60]').split()[0]
        assert tyrant('wait',g,'--timeout','1',code=3).startswith('Not finished after 1 seconds.')
        assert '1 running' in tyrant('list')
        for args in (['new','x','--cwd','/none'],['new','x','--with','gemini'],['new','x','--with','codex@barn'],['new','x','--agents','65'],['new','x','--cwd',str(root)]):tyrant(*args,code=1)
        tyrant('cancel',g,'1')
        # A worker reports what more there is to do. It can tell what it is by this.
        assert tyrant('new','More',code=1,TYRANT_RUN=g+'-1-1')=='Put more work under "tasks" in your report instead.'
        for run in map(json.loads,(root/'argv').read_text().splitlines()):assert re.fullmatch(r'[0-9a-f]{8}-\d+-\d+',run['run'])
        # What an agent suggests waits for the human.
        before=len(list((data/'runs').iterdir()))
        out=tyrant('new','Port the tests','--brief','All of them','--edit','--check','test -d .','--allow','make fmt','--allow','git log\u202e --all','--mode','decide','--agents','9','--task','a','--task','b',CLAUDECODE='1',CLAUDE_CODE_SESSION_ID=A)
        g=out.split()[0]
        assert "Suggested. The human starts it in its vision." in out
        i=card(g,'goal')
        assert (i['title'],i['goalTitle'],i['text'],i['count'],i['write'],i['plan'],i['by'])==('An agent suggests a goal','Port the tests','All of them',2,True,False,'Claude Code session '+A)
        v=api('goal',id=g)['goal']
        assert (v['state'],v['mode'],v['maxAgents'])==('suggested','ask',4)
        assert tyrant('wait',g,code=2,CLAUDECODE='1').startswith('The human has not started this goal yet.')
        assert 'Suggested goal' in tyrant('inbox') and 'suggested' in tyrant('list')
        # Everything it would run, with what a terminal would hide.
        for text in (tyrant('inbox'),tyrant('show',g)):
            for part in ('Check after each task: test -d .','make fmt','git log⟨U+202E⟩ --all',str(top.resolve().parent)):assert part in text,(part,text)
        time.sleep(1.2)
        assert states(g)==['todo','todo'] and len(list((data/'runs').iterdir()))==before
        assert tyrant('done',g,code=1)=='Start or discard this goal first.'
        other=tyrant('new','Not this','--agent').split()[0]
        assert card(other,'goal')['by']=='An agent'
        goal(action='discard',id=other)
        assert api('goal',400,id=other)['error']=='Unknown goal' and tyrant('show',other,code=1).startswith('There is no goal')
        goal(action='state',id=g,state='active')
        assert goal(400,action='discard',id=g)['error']=='Only a suggested goal can be discarded.'
        settle(g,*['done']*4)
        many=[tyrant('new',f'Idea {i}','--agent').split()[0] for i in range(20)]
        assert tyrant('new','One more','--agent',code=1)=='20 suggested goals already wait for the human.'
        for id_ in many:goal(action='discard',id=id_)
        # A wait goes on after a restart of the server, which has another address then.
        g=tyrant('new','Outlive','--task','[fake:sleep:4]','--with','codex').split()[0]
        settle(g,'running')
        waits=subprocess.Popen([str(BIN),'goal','wait',g],env=dict(HOME=str(root),PATH=str(root)),stdout=subprocess.PIPE,text=True)
        time.sleep(.5)
    # The file of a server that ended leads nowhere.
    assert file.exists() and tyrant('list',code=1)==down
    p=start(root,'--max-agents','64')
    try:
        assert 'Finished.' in waits.communicate(timeout=30)[0] and waits.returncode==0
        assert json.loads(file.read_text())['pid']==p.pid
        p.send_signal(signal.SIGINT)
        assert p.wait(timeout=5)==-signal.SIGINT and tyrant('list',code=1)==down
    finally:stop(p)

TAILNET='mac.tail1.ts.net'
def tailscale(root,state,port=0):
    """A fake Tailscale in this state: absent, stopped, idle, served, funnel or raw. It writes down how it is called."""
    tool=root/'tailscale'
    if state=='absent':return tool.unlink(missing_ok=True)
    web={TAILNET+':443':dict(Handlers={'/':dict(Proxy=f'http://127.0.0.1:{port}')})}
    serve=dict(served=dict(TCP={'443':dict(HTTPS=True)},Web=web),funnel=dict(TCP={'443':dict(HTTPS=True)},Web=web,AllowFunnel={TAILNET+':443':True}),raw=dict(TCP={'443':dict(TCPForward=f'127.0.0.1:{port}')})).get(state,{})
    own=dict(BackendState='Stopped' if state=='stopped' else 'Running',Self=dict(DNSName=TAILNET+'.',UserID=7),User={'7':dict(LoginName='Me@example.com')})
    # Replaced in one step, because the server may be about to run it.
    new=root/'tailscale.new'
    new.write_text(f'''#!{sys.executable} -IS
import json,sys
with open({str(root/'tailscale-log')!r},'a') as f:f.write(' '.join(sys.argv[1:])+'\\n')
print(json.dumps({serve!r} if sys.argv[1]=='serve' else {own!r}))
''')
    new.chmod(0o700)
    new.rename(tool)
def looked(root):
    """Tyrant asked, and changed nothing."""
    assert set((root/'tailscale-log').read_text().splitlines())<={'status --json','serve status --json'}
def visit(port,path,*who,host=None,method='GET',body=None,**headers):
    """One request as Tailscale Serve would send it, for these logins: status, headers and text."""
    c=http.client.HTTPConnection('127.0.0.1',port,timeout=10)
    c.putrequest(method,path,skip_host=True)
    c.putheader('Host',TAILNET if host is None else host)
    for w in who:c.putheader('Tailscale-User-Login',w)
    for k,v in headers.items():c.putheader(k.replace('_','-'),v)
    if body is not None:c.putheader('Content-Length',str(len(body)))
    c.endheaders(body)
    r=c.getresponse()
    out=r.status,r.headers,r.read().decode()
    c.close()
    return out
def phone(root,data):
    """The human's own devices get everything, and nobody else gets anything."""
    with socket.socket() as s:
        s.bind(('127.0.0.1',0));port=s.getsockname()[1]
    tailscale(root,'served',port)
    me,at='me@example.com',TAILNET+':8443'
    with served(root,'--phone',str(port)):
        s,h,page=visit(port,'/',me,host=at)
        assert s==200 and token in page and "default-src 'self'" in h['Content-Security-Policy']
        for path in ('/app.js','/goals.js','/text.js','/style.css','/logo.svg','/manifest.json'):assert visit(port,path,me,host=at)[0]==200,path
        def post(*who,host=at,name='overview',**more):
            head={'Origin':'https://'+at,'X-Tyrant':token,'Content-Type':'application/json',**more}
            return visit(port,'/api/'+name,*who,host=host,method='POST',body=b'{}',**head)
        assert post(me)[0]==200 and json.loads(post('ME@Example.com')[2])
        # A page elsewhere, or without the key of this run, does nothing even for the human.
        for more in ({'Origin':'https://evil.example'},{'Origin':'http://'+at},{'Origin':base},{'X-Tyrant':'x'},{'Content-Type':'text/plain'},{'Sec-Fetch-Site':'cross-site'}):
            assert post(me,**more)[0]==403,more
        for who,more in [((),{}),(('bob@example.com',),{}),((me,'bob@example.com'),{}),((me,me),{}),((me,),{'Tailscale-Funnel-Request':'?1'}),((me,),dict(host=f'127.0.0.1:{port}')),((me,),dict(host='evil.example')),((me,),dict(host='other.tail1.ts.net'))]:
            host=more.pop('host',at)
            for s,_,text in (visit(port,'/',*who,host=host,**more),post(*who,host=host,**more)):
                assert s==403 and token not in text,(who,more)
        # The page of this computer does not take names from Tailscale.
        assert visit(int(base.rsplit(':',1)[1]),'/',me,host=at)[0]==403
        assert api('phone-status')['url']==f'https://{TAILNET}/' and api('phone-status')['listening']==port
    # Where a visitor can say who they are, nobody gets in. The same without Tailscale.
    for state in ('raw','stopped','idle','absent'):
        tailscale(root,state,port)
        with served(root,'--phone',str(port)):assert visit(port,'/',me,host=at)[0]==403,state
    looked(root)
def share(root,data):
    """What others may read, and that nobody gets further."""
    alice,bob='alice@example.com','bob@example.com'
    tailscale(root,'idle')
    with served(root):
        # There is no second port unless it is asked for.
        v=api('share-status')
        assert (v['listening'],v['installed'],v['connected'],v['served'],v['url'])==(None,True,True,False,None),v
        pid=json.loads((data/'server.json').read_text())['pid']
        ports=lambda pid:[l for l in subprocess.run(['/usr/sbin/lsof','-nP','-a','-p',str(pid),'-iTCP','-sTCP:LISTEN','-Fn'],capture_output=True,text=True).stdout.splitlines() if l[0]=='n']
        if Path('/usr/sbin/lsof').exists():assert ports(pid)==['n'+base.removeprefix('http://')],ports(pid)
    top=repository(root,'shop')
    with served(root,'--share','0','--max-agents','16'):
        port=api('share-status')['listening']
        assert port and f':{port}' not in base
        pid=json.loads((data/'server.json').read_text())['pid']
        if Path('/usr/sbin/lsof').exists():assert sorted(ports(pid))==sorted(['n'+base.removeprefix('http://'),f'n127.0.0.1:{port}']),ports(pid)
        get=lambda path,*who,**options:visit(port,path,*(who or [alice]),**options)
        # A goal with everything that is not for others: a question, a rule, a check and a review that failed.
        g=isolated('shop','Fix the shop','[fake:write:a.txt:in '+str(top/'app')+']','[fake:ask:Which vault?]','[fake:reviewfail]','[fake:fail]',brief=f'All of {root} and {top}',check='test -d . # secret-check',commands=['secret-command'],review=True,runners=[CODEX,dict(CLAUDE,model='secret-model')],maxAgents=8)
        other=create('Not for you','x')
        until(lambda:states(g)[1]=='asking')
        goal(action='answer',id=g,n=2,answer='secret-answer',remember=True)
        goal(action='add-task',id=g,title='Later',brief='',rule='secret-rule')
        until(lambda:len(tasks(g))>=9 and states(g).count('failed')==2 and all(s in ('done','failed') for s in states(g)))
        own=f'/api/goal/{g}'
        rest=['/','/text.js','/share.js','/share.css','/logo.svg','/api/goals',f'/g/{g}',own,own+'/task/1',own+'/diff']
        say=lambda **data:goal(id=g,login=' Alice@Example.com',**data)
        assert get('/api/goals')[2]==json.dumps(dict(goals=[],you=alice),separators=(',',':')) and get(own)[0]==404
        say(action='share')
        assert api('goal',id=g)['shares'][0]['seen']==0
        # Who it is counts for every single file.
        for path in rest:
            for who,options in [((),{}),(('',),{}),((alice,alice),{}),((alice,bob),{}),((alice,),dict(Tailscale_Funnel_Request='?1')),((alice,),dict(host='example.com')),((alice,),dict(host=base.removeprefix('http://'))),((alice,),dict(host=f'{TAILNET}.evil.com')),((alice,),dict(host='')),((),dict(Tailscale_User_Name='Alice'))]:
                status,_,text=visit(port,path,*who,**options)
                assert status==403 and 'could not see who you are' in text,(path,who,options,status)
        for host in (TAILNET,TAILNET.upper(),TAILNET+':8443',f'127.0.0.1:{port}',f'localhost:{port}'):assert get(own,host=host)[0]==200,host
        for who in (alice,alice.upper(),f' {alice} '):assert get(own,who)[0]==200
        status,headers,nothing=get('/api/goal/00000000')
        assert status==404
        for path in rest[6:]:assert get(path,bob)[::2]==(404,nothing) and get(path.replace(g,other))[::2]==(404,nothing),path
        for path in rest[:-1]:
            status,headers,_=get(path)
            assert status==200,path
            for name,value in {'Cache-Control':'no-store','X-Content-Type-Options':'nosniff','Referrer-Policy':'no-referrer','X-Frame-Options':'DENY'}.items():assert headers[name]==value
            policy=headers['Content-Security-Policy']
            assert "default-src 'self'" in policy and "frame-ancestors 'none'" in policy and 'unsafe' not in policy
        # Nothing of the page of the human is here, in any spelling.
        web=(BIN.parents[2]/'src/web.rs').read_text()
        paths=set(re.findall('^ +"(/api/[a-z-]+)"',web,re.M))|{'/app.js','/goals.js','/style.css','/index.html','/favicon.ico'}
        assert len(paths)>20 and {'/api/overview','/api/goal','/api/goal-action','/api/action','/api/share-status'}<=paths
        for path in [*paths,'/api/goal/../overview',f'/api/goal/{g}/../{other}',f'/api/goal/..%2f{other}',f'/g/../api/goal/{other}',f'/g/{g}/',f'{own}?n=1',f'{own}/task/1/../2','/../Cargo.toml','//api/goals',f'/api/goal/{g}%00']:
            for method in ('GET','HEAD','POST'):
                status,_,text=get(path,method=method,body=b'{"id":"%b"}'%other.encode() if method=='POST' else None,X_Tyrant=token,Origin=base,Content_Type='application/json')
                assert (status,text) in ((404,nothing),(404,''),(405,text)) and (status==405)==(method=='POST'),(method,path,status)
        for method in ('PUT','DELETE','PATCH','OPTIONS'):assert get(own,method=method)[0]==405
        # A long body is not waited for.
        with socket.create_connection(('127.0.0.1',port),timeout=5) as s:
            s.sendall(f'POST {own} HTTP/1.1\r\nHost: {TAILNET}\r\nTailscale-User-Login: {alice}\r\nContent-Length: 100000000\r\n\r\nx'.encode())
            assert s.recv(99).startswith(b'HTTP/1.1 405')
        # Everyone who is still sending one keeps a place, of which there are sixteen.
        slow=[socket.create_connection(('127.0.0.1',port),timeout=5) for _ in range(16)]
        for s in slow:
            s.sendall(f'POST / HTTP/1.1\r\nHost: {TAILNET}\r\nContent-Length: 100000000\r\n\r\nx'.encode())
            assert s.recv(99).startswith(b'HTTP/1.1 403')
        assert get(own)[0]==503
        for s in slow:s.close()
        until(lambda:get(own)[0]==200)
        # What the human chose, and nothing else, whatever the page asks for.
        def seen():
            v=json.loads(get(own)[2])
            # The fake agent repeats the answer in its result of task 2, and a marker in its brief asks the question.
            texts=[get(p)[2] for p in rest]+[get(f'{own}/task/{t["n"]}')[2] for t in v['tasks'] if t['n']!=2]
            for word in ('secret','vault',str(root),str(root.resolve()),'fake-','Codex','Claude','Add a test','reviewer','supported','workspace','second',other,bob):
                for text in (t for i,t in enumerate(texts) if i not in (1,2,3)):assert word not in text,(word,text[:2000])
            return v
        v=seen()
        assert 'notes' not in v and not v['changes'] and get(own+'/diff')[0]==404
        assert v['goal']['title']=='Fix the shop' and v['goal']['brief']=='All of … and …' and v['goal']['counts']['failed']==2,v['goal']
        first=json.loads(get(own+'/task/1')[2])['task']
        assert first['result'].startswith('Finished: ') and first['finished'] and '…' in first['brief'],first
        for n in [t['n'] for t in tasks(g) if t['kind']=='review' or t['state']=='failed']:assert not json.loads(get(own+f'/task/{n}')[2])['task']['result']
        goal(action='share',id=g,login=bob)
        say(action='share',notes=True)
        v=seen()
        assert len(v['notes'])>=3 and not any('Decision' in n['text'] for n in v['notes'])
        assert {n['text'] for n in api('goal',id=g)['notes'] if 'Decision' in n['text']} and get(own+'/diff')[0]==404
        say(action='share',changes=True)
        v=seen()
        d=json.loads(get(own+'/diff')[2])
        assert 'notes' not in v and v['changes'] and '+in …' in d['diff'] and 'a.txt' in d['stat'],d
        shares=api('goal',id=g)['shares']
        assert [(s['login'],s['notes'],s['changes'],s['seen']>0) for s in shares]==[(alice,False,True,True),(bob,False,False,False)]
        assert next(x for x in api('overview')['goals'] if x['id']==g)['shared']==2
        # Closing keeps them. Ending it works at once.
        goal(action='state',id=g,state='done',discard=True)
        assert json.loads(get(own)[2])['goal']['state']=='done'
        say(action='unshare')
        for path in rest[6:]:assert get(path)[::2]==(404,nothing)
        assert get(own,bob)[0]==200 and 'not shared' in say(action='unshare',expected=400)['error']
        assert 'email address' in goal(400,action='share',id=g,login='alice')['error']
        s=create('Suggested','x',suggested=True)
        assert 'Start or discard' in goal(400,action='share',id=s,login=alice)['error']
        # The port of the human does not care who Tailscale says it is.
        main=int(base.rsplit(':',1)[1])
        assert visit(main,'/',alice)[0]==403 and visit(main,'/',alice,host=f'127.0.0.1:{port}')[0]==403
        assert visit(main,'/',alice,host=f'127.0.0.1:{main}')[2]==visit(main,'/',host=f'127.0.0.1:{main}')[2]
        assert visit(main,own,alice,host=f'127.0.0.1:{main}')[0]==404
        assert visit(main,'/api/goal',alice,host=f'127.0.0.1:{main}',method='POST',body=b'{}',Content_Type='application/json')[0]==403
        # From a terminal, by the human only.
        def tyrant(*args,**options):return command(root,*args,**options)
        assert tyrant('share',g[:5],' Carol@Example.com','--notes','--yes')=='Shared with Carol@Example.com.'
        assert re.search(r'^bob@\S+ +last opened just now\ncarol@\S+ +not opened yet +notes$',tyrant('shares',g,'--yes'))
        assert tyrant('unshare',g,'carol@example.com','--yes')=='No longer shared with carol@example.com.'
        assert tyrant('share',g,alice,code=1)=='Run this in a terminal, or add --yes.'
        for line in (['share',g,alice],['unshare',g,bob],['shares',g]):
            assert tyrant(*line,'--yes',code=1,CLAUDECODE='1')=='Only the human can share a goal.'
        # What is left to do. Asked for again, it is looked at again.
        for state,want in [('absent',(False,False,False,False,False)),('stopped',(True,False,False,False,False)),('idle',(True,True,False,False,False)),('served',(True,True,True,False,False)),('funnel',(True,True,True,True,False)),('raw',(True,True,False,False,True))]:
            tailscale(root,state,port)
            v=api('share-status',refresh=True)
            assert tuple(v[k] for k in ('installed','connected','served','funnel','raw'))==want and v['url']==(f'https://{TAILNET}/' if want[2] else None),(state,v)
            assert api('share-status')==v
        looked(root)
    with served(root,'--share','0','--read-only'):
        port=api('share-status')['listening']
        assert visit(port,own,bob)[0]==200 and visit(port,own,alice)[0]==404
        assert goal(400,action='share',id=g,login=alice)['error']=='Action unavailable'

def counts(id_):
    return {k:n for k,n in api('goal',id=id_)['goal']['counts'].items() if n}
def every(title,task,items,**data):
    """A goal with the same task for many items."""
    return create(title,**dict(dict(tasks=None,each=dict(task=task,items=items),maxAgents=64),**data))
def each(root,data):
    """One instruction for many items, rules that hold for a folder, and the scorecard."""
    top=repository(root,'shop',**{f'src/{n}.py':'' for n in ('a','b','deep/c')},**{'docs/index.md':''})
    (top/'src/new.py').touch()
    loose=root/'workspace/loose'
    for f in ('x.py','sub/y.py','.hidden/z.py','node_modules/m.py'):
        (loose/f).parent.mkdir(parents=True,exist_ok=True)
        (loose/f).touch()
    (loose/'out').symlink_to(root)
    for f in (' a.py','a\nb.py','c\t.py'):(loose/f).touch()
    with served(root,'--max-agents','64'):
        found=lambda cwd,pattern:api('files',cwd=cwd,pattern=pattern)
        assert found('shop','src/**/*.py')==dict(files=['src/a.py','src/b.py','src/deep/c.py'],more=False,text='')
        assert found('shop/src','*.py')['files']==['a.py','b.py']
        assert found('loose','**/*.py')==dict(files=['sub/y.py','x.py'],more=False,text='3 files with unusual names were left out.')
        assert found('loose','out/**')['files']==[]
        for bad in (dict(cwd='..',pattern='*'),dict(cwd='shop',pattern=' ')):api('files',400,**bad)
        for bad in (dict(items=[]),dict(items=['x'*501]),dict(items=[str(i) for i in range(5001)]),dict(items=['a'],task=' '),dict(items='a')):
            goal(400,action='create',title='x',cwd='.',runners=[CODEX],each=dict(dict(task='Do {item}'),**bad))
        # Three are tried, and nothing else starts until the human has seen them, in any mode.
        names=[f'page {i}' for i in range(1,301)]
        g=every('Pages','Look at {item}',names+['page 7',' '],mode='decide')
        assert api('goal',id=g)['goal']['budget']==300 and not inbox(g)
        until(lambda:inbox(g))
        i=card(g,'tried')
        assert (i['count'],i['tried'],i['items'],[t['text'] for t in i['trial']])==(297,3,300,[f'Finished: Look at page {n}' for n in (1,2,3)])
        assert goal(400,action='approve-plan',id=g)['error']==goal(400,action='reject-plan',id=g)['error']=='Task changed. Reload the goal.'
        time.sleep(1.2)
        assert counts(g)==dict(done=3,proposed=297) and len(inbox(g))==1
        goal(400,action='continue',id=g,task='')
        begin=time.monotonic()
        goal(action='continue',id=g,task='Check twice')
        assert goal(400,action='continue',id=g)['error']=='Task changed. Reload the goal.'
        until(lambda:counts(g)==dict(done=300),60)
        took=time.monotonic()-begin
        last=api('task',id=g,n=300)['task']
        assert (last['title'],last['brief'],last['result'])==('Check twice','Check twice\nItem: page 300','Finished: Check twice')
        assert api('task',id=g,n=3)['task']['brief']=='Look at page 3' and inbox(g)[0]['kind']=='finished'
        v=api('goal',id=g,filter='page 299')
        assert [t['n'] for t in v['tasks']]==[299] and v['found']['done']==1
        # Stop after the trial.
        g=every('Stop','Try {item}',names[:10])
        until(lambda:inbox(g))
        goal(action='stop-each',id=g)
        assert counts(g)==dict(done=3,cancelled=7) and inbox(g)[0]['kind']=='finished'
        # Five thousand items: in every state, with long texts.
        names=[f'app/module{i%40}/component_{i}.py' for i in range(5000)]
        at=time.monotonic()
        g=every('Everything','Add type hints to {item}\n'+'Change nothing else. '*40,names,suggested=True)
        made=time.monotonic()-at
        edit(data,"""UPDATE tasks SET state=CASE n%10 WHEN 0 THEN 'todo' WHEN 1 THEN 'failed' WHEN 2 THEN 'proposed' WHEN 3 THEN 'cancelled' ELSE 'done' END,
            result=?,feedback=?,updated=n WHERE goal=?""",[('Added the hints. '*120,'Could not import it. '*40,g)])
        edit(data,"UPDATE goals SET state='paused' WHERE id=?",[(g,)])
        def best(**ask):
            took=[]
            for _ in range(7):
                at=time.monotonic()
                v=api('goal',id=g,**ask)
                took.append((time.monotonic()-at)*1000)
            return min(took),len(json.dumps(v,ensure_ascii=False,separators=(',',':')).encode()),v
        ms,size,v=best()
        assert len(v['tasks'])==1000 and v['found']==v['goal']['counts'] and v['found']['done']==3000
        assert ms<100 and size<1e6,(ms,size)
        page=api('goal',id=g,state='done',offset=2900)
        assert len(page['tasks'])==100 and set(page)=={'tasks','found'}
        slow,_,v=best(filter='component_4711.py')
        assert [t['n'] for t in v['tasks']]==[4712] and slow<100,slow
        assert 4712 in [t['n'] for t in api('goal',id=g,n=4712)['tasks']]
        print(f'Items: 297 tasks in {took:.1f} s. A goal of 5,000: made in {made*1000:.0f} ms, read in {ms:.1f} ms with {size/1000:.0f} KB, filtered in {slow:.1f} ms')
        goal(action='state',id=g,state='done')

        # A rule answers the same question in the same repository, and nowhere else.
        ask='[fake:ask:Which currency?]'
        first,near,far=[create(t,ask,cwd=c) for t,c in (('First','shop/app'),('Far','loose'),('Near','loose'))]
        until(lambda:all(inbox(x) for x in (first,near,far)))
        goal(action='answer',id=first,n=1,answer='euro',remember=True)
        rule,=api('rules')['rules']
        assert (rule['text'],rule['folder'],rule['goal'],rule['enabled'])==('Which currency? → euro',str(top.resolve()),first,True)
        g=create('Docs',ask,cwd='shop/docs')
        settle(g,'done')
        v=api('goal',id=g)
        assert v['tasks'][0]['answer']=='euro' and any(e['text']=='Answered by your rule: euro' for e in v['events'])
        assert '\n## Rules from the human\n\n- Which currency? → euro\n' in json.loads((data/'runs'/(g+'-1-1')/'spec.json').read_text())['prompt']
        g=create('Loose',ask,cwd='loose')
        until(lambda:inbox(g))
        assert states(g)==['asking']
        for bad in (dict(text=''),dict(text='x'*501),dict(text='x',folder=str(root)),dict(text='x',folder='none')):goal(400,action='add-rule',**bad)
        n=goal(action='add-rule',text='Write plain words',folder='loose')['rule']
        goal(action='update-rule',rule=n,text='Write short words',folder='',enabled=False)
        assert [(r['text'],r['folder'],r['enabled']) for r in api('rules')['rules']]==[('Write short words','',False),('Which currency? → euro',str(top.resolve()),True)]
        # The two parts of an answer change on their own, and stay whole.
        long='€'+'uro '*499+'x'
        assert len(long)==1998
        goal(action='update-rule',rule=rule['id'],answer=long)
        goal(400,action='update-rule',rule=rule['id'],text='x')
        goal(400,action='update-rule',rule=rule['id'],answer='x'*2001)
        now=next(r for r in api('rules')['rules'] if r['id']==rule['id'])
        assert (now['text'],now['question'],now['answer'])==('Which currency? → '+long,'Which currency?',long)
        assert goal(400,action='answer',id=g,n=1,answer='x'*2001,remember=True)['error'].startswith('Only a question and an answer of up to 2,000')
        assert states(g)==['asking']
        # What does not fit into a prompt is refused.
        fill=[goal(action='add-rule',text=f'{i:02}'+'y'*489)['rule'] for i in range(12)]
        assert goal(400,action='add-rule',text='y'*500,folder='shop')['error'].startswith('The rules for this folder are too long together (8,')
        for r in fill:goal(action='remove-rule',rule=r)
        goal(action='remove-rule',rule=n)
        goal(400,action='remove-rule',rule=n)

        # The scorecard after a known mix.
        mix=dict(CLAUDE,model='mix-1')
        a=create('Mix',*['plain']*8,'[fake:fail]','[fake:fail]','[fake:ask]',runners=[mix],maxAgents=16)
        b=isolated('shop','Checked','[fake:write:bad.txt:x]',check='test -f good.txt',runners=[mix])
        c=isolated('shop','Clash',*[f'[fake:sleep:1][fake:write:app/line.txt:{x}]' for x in 'xy'],runners=[mix])
        d=create('Reviewed','[fake:reviewfail]','plain',runners=[mix],review=True)
        until(lambda:states(a)[8:]==['failed','failed','asking'])
        goal(action='answer',id=a,n=11,answer='eu')
        settle(a,*['done']*8,'failed','failed','done')
        settle(b,'done')
        settle(c,'done','done')
        until(lambda:states(d)[:2]==['done']*2)
        score,=[x for x in api('scores',days=30)['scores'] if x['model']=='mix-1']
        assert score['results']==dict(passed=14,failed=6,asked=1,check=1,conflict=1,rejected=1),score
        # Of 16 tasks, 11 passed the first time: 8 and the one that asked, one of those that clashed, one of the reviewed.
        assert [score[k] for k in ('attempts','tasks','fresh','passed','problem')]==[24,16,16,11,'failed'],score
        assert score['share']==11/16 and 0<=score['minutes']<1
        named={(x['agent'],x['model']) for x in api('scores')['scores']}
        assert named=={('Claude Code','mix-1'),('Claude Code','claude-opus-5'),('Codex','default model')},named
    with served(root,'--read-only'):
        assert api('rules')['rules'] and api('scores')['scores'] and goal(400,action='add-rule',text='x')['error']=='Action unavailable'

def scale(root,data):
    """A thousand tasks, 64 at once."""
    with served(root,'--max-agents','64'):
        begin=time.monotonic()
        many,finished=thousand()
        until(finished,180)
        took=time.monotonic()-begin
        at=time.monotonic()
        v=api('overview')
        ms=(time.monotonic()-at)*1000
        rows=[g for g in v['goals'] if g['id'] in many]
        assert len(rows)==20 and all(g['total']==50 and g['counts']['done']==50 and sum(g['counts'].values())==50 for g in rows)
        assert ms<300,ms
        print(f'Goals: 1,000 tasks in {took:.1f} s, up to {finished.top} at once, overview in {ms:.1f} ms')

def demo(port):
    """Seed goals in every state, then serve until stopped. Nothing here is checked."""
    signal.signal(signal.SIGTERM,lambda *_:sys.exit())
    rng=random.Random(7)
    script={}
    def job(title,summary='',brief='',sleep=0,**report):
        script[title]=dict({'summary':summary} if summary else {},**report)
        return dict(title=title,brief=brief+(f'\n[fake:sleep:{sleep}]' if sleep else ''))
    def add(title,brief,jobs,**data):
        (root/'demo.json').write_text(json.dumps(script))
        return goal(tasks=jobs,**dict(dict(action='create',title=title,brief=brief,cwd='.',write=True,maxAgents=6,review=False,plan=False,runners=[CODEX,CLAUDE]),**data))['id']
    def reach(id_,test):
        until(lambda:test(states(id_)),90)
    with home() as root:
        p=start(root,'--max-agents','64','--port',str(port))
        try:
            print('Seeding the demo goals…',flush=True)
            # What all of it leads to. Agents tested each once, and suggest what is missing.
            def lead(title,about,cwd,aims,missing,idea,**more):
                script['Test: '+title]=dict(summary='Not every aim is met.',aims=[dict(aim=i,met=not m,proof=m or 'Checked by hand.') for i,m in enumerate(missing,1)])
                script['Discover: '+title]=dict(summary='One gap is left.',goals=[dict(dict(title=idea,write=True),**more)])
                v=add(title,about,[],cwd=cwd,write=False,vision='',watch=dict(aims=[dict(text=a) for a in aims]))
                until(lambda:any(i['vision']==v for i in api('overview')['suggested']))
                return v
            release=lead('Releases that take no work','A release costs two days of checking today. It should cost a click.','.',['The whole test suite runs in under five minutes','A release needs one command','Users learn what changed without asking'],['It takes 26 minutes.','Nine steps are done by hand.',''],
                'Sign the release files',brief='Sign each file while it is built, and publish the key.',why='Two users asked how to tell that a download is genuine.',done=[dict(aim='Every file has a signature that the docs explain how to check')])
            shop=lead('A shop that works in every city','We open in eight cities this year. Nothing in the shop may assume the first one.','.',['Each city has its own pages','Customers read everything in their language'],['No city has a page yet.','Only English is there.'],
                'Show opening hours in the local time',brief='The pages show the time zone of the head office.',why='Customers in two cities came to a closed shop.',done=[dict(aim='Each page shows the hours of its own city')])
            code=lead('Code that is easy to change','A new colleague should be able to change anything in their first week.','.',['Every public function has types','No module depends on an unmaintained library'],['Types are missing in 42 files.','The date library is no longer maintained.'],
                'Explain each module in one paragraph',brief='Add a short text at the top of each module: what it is for and what it is not.',why='New people ask the same five questions.',done=[dict(aim='Each module starts with such a text')],labels=['docs'])
            # Finished and put away.
            g=add('Publish the changelog feed','Offer the changelog as an Atom feed next to the page.',[
                job('Generate the feed at build time','The build now writes changelog.xml with the latest 30 entries.'),
                job('Link the feed from the page','Added the alternate link and a visible subscribe link.')],vision=release)
            reach(g,lambda s:set(s)=={'done'})
            goal(action='state',id=g,state='done')
            # Finished, waiting to be closed.
            guided(root)
            g=add('Handle rate limits in the client','The client fails on the first refused request. It should wait and try again, and the docs should say so.',[
                job('Describe the limits','The page now names the status code and the Retry-After header.'),
                job('Wait and try again','The client waits as long as the server asks, up to three times.'),
                job('Test the retries','Added a test with one refused and one accepted request.')],cwd='client',check='test -f app/client.py',vision=code)
            reach(g,lambda s:set(s)=={'done'})
            g=add('Write the HTTP API reference','Every public endpoint needs a description, its parameters and one working example.',[
                job('List the public endpoints','Found 34 public endpoints. Six had no description at all.',notes=['Endpoints under /internal are not public and must stay out of the reference.']),
                job('Document the search endpoints','Described 9 endpoints with one tested example each.'),
                job('Document the export endpoints','Described 12 endpoints. The CSV example uses the sample data set.'),
                job('Document the account endpoints','Described 13 endpoints and their error codes.')],vision=code)
            reach(g,lambda s:set(s)=={'done'})
            # Paused half way.
            g=add('Rename the invoices module to billing','Move the module without breaking existing imports. Keep the old name working for one release.',[
                job('Find every import of the old module','Found 61 imports in 23 files. Four are built from strings.',notes=['Four imports are built from strings. A plain search and replace misses them.']),
                job('Add the new module with a compatibility alias','The new module is in place. The old name forwards to it and warns once.')],vision=code)
            reach(g,lambda s:set(s)=={'done'})
            goal(action='state',id=g,state='paused')
            for title in ['Update imports in the web client','Update imports in the background jobs','Rename the database views','Remove the old name from the docs']:
                goal(action='add-task',id=g,title=title,brief='Use the new module name. Leave the alias alone.',after=[2])
            # A vision: what agents found for it, what is reached, what runs and what waits for taste.
            app=root/'workspace/notes'
            (app/'tools').mkdir(parents=True)
            (app/'tools/check_sync').write_text('#!/bin/sh\nexit 0\n')
            (app/'tools/check_sync').chmod(0o700)
            trust='A notes app that people trust with everything'
            script['Test: '+trust]=dict(summary='One of two aims is met.',aims=[dict(aim=1,met=True,proof='The start page has one button and the search field. Both steps took three clicks.'),dict(aim=3,met=False,proof='Editing works offline. Search and images still ask the server.')])
            script['Discover: '+trust]=dict(summary='Two gaps are left.',goals=[
                dict(title='Search without a connection',brief='Search asks the server for every word. Keep an index on the device and use it when there is no connection.',why='Search is the part that people miss most when they are offline.',done=[dict(aim='Search finds the same notes with and without a connection',command='./tools/check_sync search'),dict(aim='The index is updated when a note changes on another device')],labels=['offline'],write=True),
                dict(title='Show images without a connection',brief='Images are loaded from the server every time. Keep those of recent notes on the device.',why='A note without its images looks broken.',done=[dict(aim='Images of the last 200 notes open without a connection')],labels=['offline'],write=True)])
            v=add(trust,'People lose notes in other apps and stop trusting them. Ours has to work everywhere, always. No accounts, no cloud lock-in.',[],cwd='notes',write=False,vision='',watch=dict(aims=[dict(text='A new person writes a note and finds it again within a minute'),dict(text='No note is lost when two devices change it',command='./tools/check_sync'),dict(text='Everything works without a connection'),dict(text='It feels calm and instant',taste=True)]))
            until(lambda:len(api('overview')['suggested'])==5)
            part=dict(cwd='notes',vision=v)
            g=add('Open any note in under a second','Large notes take four seconds.',[job('Load the text before the images','The text is there after 0.3 seconds.')],labels=['speed'],**part)
            reach(g,lambda s:set(s)=={'done'})
            goal(action='state',id=g,state='done')
            script['Test: A calmer first screen']=dict(summary='The aim is met.',aims=[dict(aim=1,met=True,proof='One button, the search field and the last five notes.')])
            g=add('A calmer first screen','New people see eleven buttons. Keep what they need on the first day.',[job('Remove what is not needed on the first day','Eight buttons moved into the menu.')],labels=['first use'],watch=dict(aims=[dict(text='Nothing on the first screen needs an explanation'),dict(text='The colours are calm',taste=True)]),**part)
            until(lambda:inbox(g))
            add('Import notes from other apps','People bring years of notes. Nothing may get lost on the way.',[
                job('Read the export of the three largest apps','All three can be read. One has no dates.'),
                job('Keep folders and dates','Mapping folders to labels.',sleep=2400)],labels=['first use'],watch=dict(aims=[dict(text='Every note of a sample export arrives with its date')]),**part)
            # A plan to approve.
            script['Plan: Add offline mode to the notes app']=dict(summary='Five tasks. Storage comes first, sync and the status badge can then run side by side.',tasks=[
                dict(title='Store notes in a local database',brief='Keep every note and its last synced version on the device.'),
                dict(title='Queue edits made without a connection',brief='Save each edit with its time and send it once the connection is back.',after=[1]),
                dict(title='Resolve edits to the same note',brief='Keep both versions when two devices changed one note, and let the user choose.',after=[2]),
                dict(title='Show the sync status of each note',brief='A small badge: synced, waiting or in conflict.',after=[1]),
                dict(title='Test the app with the network switched off',brief='Cover start, edit, delete and reconnect.',after=[2,3,4])])
            add('Add offline mode to the notes app','Notes must open and save without a connection and sync when it returns.',[],plan=True,labels=['offline'],**part)
            # Two questions, with work waiting behind them.
            g=add('Prepare version 2.0 of the command line tool','Collect the breaking changes, write the upgrade guide and build the release.',[
                job('Collect the breaking changes','Seven breaking changes since 1.8. Two affect the configuration file.',notes=['The configuration key "output" was renamed to "format".']),
                job('Decide how old configuration files are read',status='blocked',ask=dict(question='Version 1 configuration files no longer parse. Should 2.0 convert them automatically or stop with instructions?',options=['Convert automatically','Stop with instructions'])),
                job('Choose the minimum supported system version',status='blocked',ask=dict(question='Dropping the two oldest system versions makes the binary 40% smaller, but 6% of installs still use them. Drop them in 2.0?',options=['Drop them','Keep them until 3.0']))],vision=release)
            goal(action='add-task',id=g,title='Write the upgrade guide',brief='One section per breaking change, with before and after.',after=[1,2])
            goal(action='add-task',id=g,title='Build the release binaries',brief='All supported platforms, with checksums.',after=[3])
            goal(action='add-task',id=g,title='Test an upgrade from 1.8',brief='Upgrade a real 1.8 setup and run the main commands.',after=[2,3])
            # The same question from many tasks, and the same failure of others.
            ports='Berlin Lisbon Madrid Oslo Paris Prague Rome Vienna'.split()
            ask=dict(question='The old price list has no currency. Which one should the new pages show?',options=['Euro','The currency of the visitor'])
            add('Rebuild the store pages','Each city gets a new page with prices, opening hours and a map.',[
                *[job(f'Build the page for {p}',status='blocked',ask=ask) for p in ports],
                *[job(f'Load the map of {p}',f'Loaded the map of {p}.',brief='[fake:error:The map server refused request {n}: quota exceeded]') for p in ports[:5]]],maxAgents=16,vision=shop)
            # A goal that decides by itself.
            g=add('Translate the help pages','All 40 help pages in German, with the same structure.',[
                job('Translate the glossary first','Translated 64 terms. The other pages use them.',notes=['Assumption: product names stay in English, because the logo and the menus do too.']),
                job('Translate the setup pages','Translated 12 pages.',notes=['Assumption: readers are addressed formally ("Sie"), as on the current German home page.']),
                job('Translate the billing pages','Translated 9 pages.',notes=['Assumption: amounts keep the English number format until the shop itself changes.'])],mode='decide',vision=shop)
            reach(g,lambda s:set(s)=={'done'})
            # A task that gave up.
            add('Cut the nightly build time in half','The nightly build takes 48 minutes. Find where the time goes and bring it under 24.',[
                job('Measure each build stage','Linking takes 19 of 48 minutes. Tests take 14, packaging 6.',notes=['Linking is the slowest stage: 19 of 48 minutes.']),
                job('Cache compiled dependencies','A warm cache saves 8 minutes per build.'),
                job('Switch to the faster linker',status='failed',summary='The faster linker is not installed on the build machine and I have no permission to add it.'),
                job('Split the test stage into four shards','Measuring how evenly the shards divide.',sleep=2400)],vision=release)
            # Reviewed work: accepted, sent back, and being checked right now.
            script['Review: Reject files with a false extension']=dict(sleep=1800)
            script['Review: Limit the upload size']=dict(verdict='pass',summary='The limit holds for chunked uploads too.')
            script['Review: Store uploads outside the web root']=dict(verdict='pass',summary='Checked the paths and the permissions. Nothing is reachable directly.')
            add('Harden the file upload endpoint','Uploads must be safe with untrusted users. Every change needs a second pair of eyes.',[
                job('Limit the upload size','Requests over 20 MB are refused before the body is read.'),
                job('Store uploads outside the web root','Files now live in a private folder and are served through a signed link.'),
                job('Reject files with a false extension','The content type is read from the file itself and must match the extension.'),
                job('Limit uploads per user and hour','Adding a counter per user.',sleep=3000)],review=True,vision=shop)
            # What an agent asked for, from a terminal.
            add('Replace the date library','The date library is no longer maintained and is used in 41 files. Move them to the built-in functions, module by module, and compare the output before and after.',[
                dict(title=t,brief='Keep the format of every date that users see.') for t in ('Replace it in the reports','Replace it in the calendar','Replace it in the exports','Remove the library')],suggested=True,by='Claude Code session 5b1f0c2e',check='pytest -q tests && python3 tools/compare_dates.py',commands=['pytest','python3 tools/compare_dates.py'],vision=code)
            # A large goal in full swing.
            parts='accounts alerts archive audit backup calendar cache comments contacts dashboards drafts editor exports filters forms gallery history imports inbox labels layouts maps metrics payments profiles queue reports search settings themes'.split()
            kinds='unit integration permission migration rendering keyboard error-handling pagination time-zone concurrency'.split()
            jobs=[job(f'Port the {k} tests of {m}',f'Ported {rng.randint(4,38)} {k} tests of {m}. All pass, {rng.uniform(.4,9):.1f} s in parallel.',f'Move the {k} tests of the {m} module to the parallel runner. Remove shared state.',sleep=0 if i<236 else rng.randint(120,3600)) for i,(m,k) in enumerate((m,k) for m in parts for k in kinds)]
            g=add('Move the test suite to the parallel runner','The suite takes 26 minutes because tests share state. Port every module so its tests run in parallel.',jobs,maxAgents=40,vision=release)
            until(lambda:counts(g).get('done',0)>=236,90)
            # The same task for many files, after the first three, and rules for all goals.
            pages=[f'src/{m}/{f}.py' for m in 'billing catalog checkout profile search shipping'.split() for f in 'api forms models queries signals tasks views'.split()]
            script['Add type hints to src/billing/api.py']=dict(summary='Typed 14 functions. The type checker finds nothing.')
            script['Add type hints to src/billing/forms.py']=dict(summary='Typed 6 classes. One field may be None, which the old code did not say.')
            script['Add type hints to src/billing/models.py']=dict(summary='Typed 9 models. Two return types are Any, because the library has no types.')
            g=add('Type the whole shop','Every module has type hints that the type checker accepts.',None,each=dict(task='Add type hints to {item}\nChange nothing else. Run the type checker on the file.',items=pages),vision=code)
            reach(g,lambda s:s.count('done')==3)
            goal(action='add-rule',text='Write every text that users see in plain English, without exclamation marks.')
            (root/'workspace/shop').mkdir()
            goal(action='add-rule',text='Which currency do prices have? → Euro, with two decimals',folder='shop')
            outcomes(root/'.tyrant',('Claude Code','claude-opus-5',212,11,dict(rejected=14,check=9,conflict=6)),('Claude Code','claude-haiku-5',64,4,dict(check=17,rejected=12)),('Codex','',131,8,dict(conflict=11,check=8)),('Codex','fast',5,3,dict(failed=2)))
            # Two more machines. One of them is out of reach while it works.
            for name in ('build-box','attic'):machine(root,name)
            meet(**{'build-box':8,'attic':4})
            repository(root,'exporter')
            add('Make the exporter resumable','A broken export starts again from the first row. It should go on where it stopped.',[
                job('Record the last exported row','The position is saved after every batch.'),
                job('Continue from the saved position','Checking the first batch after a restart.',sleep=2400),
                job('Compare two exports row by row','Comparing 40 million rows.',sleep=2400)],cwd='exporter',runners=[on('build-box',CODEX),on('attic',CLAUDE),on('build-box',CLAUDE)],vision=shop)
            until(lambda:len(launches(root/'machines/build-box',root/'machines/attic'))==3)
            (root/'ssh-down-attic').touch()
            limit(root/'.tyrant','Codex',machine='build-box',Weekly=(77,80),**{'5_hour':(92,4)})
            limit(root/'.tyrant','Claude Code',machine='attic',Weekly=(52,30),**{'5_hour':(41,1.5)})
            # One account with room, one at the reserve and one at its limit.
            data=root/'.tyrant'
            limit(data,'Claude Code',Weekly=(71,100),**{'5_hour':(58,3.1)})
            limit(data,'Claude Code',api('sessions')['profiles'][1],Weekly=(9,52),**{'5_hour':(83,4.2)})
            limit(data,'Codex',hold=2.2,reason="You've hit your usage limit.",Weekly=(34,75),**{'5_hour':(0,2.2)})
            # An interactive session that waits for permission.
            k=action('start',cwd='.',agent='Codex',prompt='Check that the project still builds')['id']
            action('steer',id=k,version=state(k,'Running')['version'],prompt='Run the tests as well')
            print(f'Tyrant demo is running at {base}/ with fake agents. Press Ctrl+C to stop.',flush=True)
            p.wait()
        except KeyboardInterrupt:pass
        finally:stop(p)

def shared(root):
    """A goal to share, one that never is, and Tailscale in every state, for the browser to put in place."""
    port=api('share-status')['listening']
    for state in ('stopped','idle','served','funnel','raw'):
        tailscale(root,state,port)
        (root/'tailscale').rename(root/('tailscale-'+state))
    top=repository(root,'shop',**{'app/prices.py':'CURRENCY = None\n'})
    write='[fake:write:app/prices.py:CURRENCY = "EUR"]'
    g=isolated('shop','Move the shop to one currency','Every price is in euro.',write,'[fake:ask:Which currency?]','[fake:sleep:600]',brief=f'Every page and every e-mail names the same currency.\n\nThe prices are in `{top}/app/prices.py`. Leave the old orders alone: they keep the currency they were made in.',runners=[CODEX],check='test -f app/prices.py')
    other=create('Prepare the salary review','Collect the numbers')
    until(lambda:states(g)==['done','done','asking','running'] and states(other)==['done'])
    return dict(ids=dict(shop=g,other=other),root=str(root),port=port)

def pocket(root):
    """Tailscale in every state for the page on the human's own devices, and a question to answer there."""
    port=api('phone-status')['listening']
    for state in ('stopped','idle','served','funnel','raw'):
        tailscale(root,state,port)
        (root/'tailscale').rename(root/('tailscale-'+state))
    g=create('Pick a region','[fake:ask]')
    settle(g,'asking')
    return dict(ids=dict(asks=g),root=str(root),port=port)

def browser(width,part,*command):
    with home() as root:
        usage(root)
        for name in ('loft','barn'):machine(root,name)
        (root/'machines/loft/.claude-work/projects').mkdir(parents=True)
        with served(root,'--max-agents','64',*(['--share','0'] if part=='share' else ['--phone','0'] if part=='phone' else []),live=True) as up:
            indexed()
            if part=='machines':guided(root)
            if part=='all':
                # A folder for the suggestions of the dialog.
                (root/'workspace/lately').mkdir()
                (root/'.codex/sessions'/f'rollout-{B[:-1]}3.jsonl').write_text(json.dumps(dict(type='session_meta',timestamp='2020-01-01T10:00:00Z',payload=dict(id=B[:-1]+'3',cwd=str(root/'workspace/lately'))))+'\n'+json.dumps(dict(type='response_item',timestamp='2020-01-01T10:00:00Z',payload=dict(type='message',role='user',content='Look at the invoices')))+'\n')
            seeds=json.dumps(dict(root=str(root)) if part=='machines' else dict(root=str(root),vision=elsewhere()) if part=='library' else matters(width) if part=='attention' else lists(width,root) if part=='each' else shared(root) if part=='share' else pocket(root) if part=='phone' else living(width,root) if part=='kept' else envisioned(width,root) if part=='vision' else improved(width,root) if part=='better' else dict(board(width,root/'.tyrant'),root=str(root)))
            p=subprocess.Popen([*command,base,width,part],env=dict(os.environ,TYRANT_GOALS=seeds))
            try:
                while p.poll() is None:
                    if (root/'restart').exists():
                        # The page asked for this. It stays where it is.
                        up[0].kill()
                        up[0].wait()
                        up[0]=start(root,'--port',base.split(':')[-1],live=True)
                        (root/'restart').unlink()
                    time.sleep(.1)
                if p.returncode:sys.exit(1)
            finally:stop(p)

def together(jobs):
    """Run this script once per {name: arguments}, several at a time.

    Each starts dozens of processes. More at once than half the cores can carry makes them wait for
    each other until time limits pass that have nothing to do with Tyrant."""
    begin=time.monotonic()
    running,failed,waiting={},[],list(jobs.items())
    most=max(2,(os.cpu_count() or 4)//2)
    try:
        while running or waiting:
            while waiting and len(running)<most:
                name,args=waiting.pop(0)
                log=tempfile.TemporaryFile('w+')
                running[name]=subprocess.Popen([sys.executable,__file__,*args],stdout=log,stderr=subprocess.STDOUT,start_new_session=True),log
            for name,(p,log) in list(running.items()):
                if p.poll() is None:continue
                del running[name]
                if p.returncode:failed.append(name)
                log.seek(0)
                print(f'{name}: {"FAILED" if p.returncode else "passed"} after {time.monotonic()-begin:.1f} s',*log.read().splitlines(),sep='\n  ',flush=True)
            time.sleep(.05)
    finally:
        for p,_ in running.values():p.terminate()
        for p,_ in running.values():p.wait()
    if failed:sys.exit('Failed: '+', '.join(failed))

def leave(*_):
    """End through the cleanup code, which a second signal must not cut short."""
    for s in (signal.SIGINT,signal.SIGTERM):signal.signal(s,signal.SIG_IGN)
    sys.exit(1)

# The longest first, so that none of them is left to run alone at the end.
PARTS=dict(phone=phone,taken=taken,cli=cli,library=library,better=better,kept=kept,aimed=aimed,share=share,each=each,scale=scale,machines=machines,trees=trees,crowd=crowd,contact=contact,workers=workers,sessions=sessions,again=again,basics=basics,failures=failures,reviews=reviews,restart=restart,guards=guards,limits=limits,landing=landing,strangers=strangers,reading=reading,reviewing=reviewing,resumed=resumed,attention=attention,alike=alike)
def main():
    args=sys.argv[1:]
    if args[:1]==['demo']:return demo(int((args[1:] or [4318])[0]))
    for s in (signal.SIGINT,signal.SIGTERM):signal.signal(s,leave)
    if args[:1]==['browser']:browser(*args[1:])
    elif args and args[0] in PARTS:
        with home() as root:PARTS[args[0]](root,root/'.tyrant')
    elif args:together({f'{name} {w}':['browser',w,part,*args] for name,part in (('Attention at','attention'),('Width','all'),('Machines at','machines'),('Items at','each'),('Library at','library'),('Kept alive at','kept'),('Vision at','vision'),('Better at','better'),('Sharing at','share'),('Phone at','phone')) for w in ('1360','768','390')})
    else:
        together({name:[name] for name in PARTS})
        print('Tyrant smoke checks passed')

if __name__=='__main__':main()

"""Offline end-to-end checks. Only fake agent executables are placed on PATH."""
from pathlib import Path
import os, subprocess, json, re, sys, tempfile, time, urllib.request, uuid

BIN = Path(__file__).resolve().parents[1] / 'target/release/tyrant'
A = '11111111-1111-4111-8111-111111111111'
B = '22222222-2222-4222-8222-222222222222'
C = '33333333-3333-4333-8333-333333333333'
FAKE = r"""
import json, os, sys
from pathlib import Path
def send(**o):
 print(json.dumps(o),flush=True)
tool=Path(sys.argv[0]).name
args=sys.argv[1:]
if tool=='ssh':
 print('tyrant-snapshot-1')
 print(json.dumps([dict(native='11111111-1111-4111-8111-111111111111',agent='Codex',title='Remote history',updated='2025-01-01'),[dict(role='user',text='remote message',at='')]]))
elif tool=='rex':
 if 'ls' in args and 'block' not in args:send(sessions=[dict(session_id='session:111111111111',label='Work')])
 elif 'ls' in args:send(blocks=[dict(block_id='block:222222222222')])
 elif 'process' in args:send(foreground=dict(pid=22,name='codex',cwd='/project'))
 elif 'program_status' in args:send(records=[dict(app='codex',state='working',owner=dict(name='codex',pid=22))])
 elif 'capture' in args:print('Test screen')
 else:sys.exit(1)
elif tool=='claude':
 if args[:1]==['agents']:
  print('[]'); sys.exit()
 if args[:2]==['auth','status']:
  name='second' if 'CLAUDE_CONFIG_DIR' in os.environ else 'default'
  send(loggedIn=True,email=name+'@example.com',subscriptionType='max',authMethod='claude.ai',orgName='org-'+name,orgId='org-'+name)
  sys.exit()
 prompt=sys.stdin.read()
 (Path.home()/'claude-env').write_text(os.environ.get('CLAUDE_CONFIG_DIR',''))
 send(type='assistant',message=dict(content=[dict(type='text',text='Claude fixture: '+prompt)]))
 send(type='result',is_error=False)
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
  elif method=='turn/start':
   assert params['threadId']==tid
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
        path.write_text('#!'+sys.executable+'\n'+FAKE)
        path.chmod(0o700)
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

def start(root,*extra,live=False):
    global base,token
    env=dict(os.environ,HOME=str(root),CODEX_HOME=str(root/'.codex'),CLAUDE_CONFIG_DIR=str(root/'.claude'),PATH=str(root))
    proc=subprocess.Popen([str(BIN),'--port','0','--workspace',str(root/'workspace'),'--peer','studio','--rex',*([] if live else ['--no-live']),*extra],env=env,stdout=subprocess.PIPE,text=True)
    base=proc.stdout.readline().strip().split()[-1].rstrip('/')
    token=re.search('name="tyrant" content="([^"]+)"',urllib.request.urlopen(base,timeout=4).read().decode()).group(1)
    return proc

def api(name,expected=200,**data):
    headers={'Origin':base,'X-Tyrant':token,'Content-Type':'application/json'}
    req=urllib.request.Request(base+'/api/'+name,data=json.dumps(data).encode(),headers=headers)
    try:r=urllib.request.urlopen(req,timeout=5)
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

def stop(p):
    p.terminate()
    p.wait(timeout=5)

def main():
    with tempfile.TemporaryDirectory() as tmp:
        root=Path(tmp)
        fixtures(root)
        payload=dict(session_id=A,rate_limits={'five_hour':{'used_percentage':38.5,'resets_at':1900777777}})
        subprocess.run([str(BIN),'claude-usage','--data-dir',str(root/'.tyrant')],input=json.dumps(payload),text=True,check=True)
        p=start(root,live=True)
        try:
            wait(lambda:len(api('sessions')['sessions'])==6)
            if len(sys.argv)>1:
                subprocess.run([*sys.argv[1:],base],check=True)
                return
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
            usage=api('details',id=local)
            assert usage['account']['windows'][0]['left']==75 and usage['association']=='matched'
            assert usage['recorded']['windows'][0]['left']==28
            assert api('details',id='Local:Codex:'+B)['association']=='different'
            assert not api('details',id='studio:Codex:'+A)['account']['email']
            assert api('details',id=default)['account']['email']=='default@example.com'
            assert api('details',id=default)['recorded']['windows'][0]['left']==61.5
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
            action('accept',id=k,version=ver)
            action('accept',400,id=k,version=ver)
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
        finally:stop(p)
        p=start(root,'--read-only')
        try:
            wait(lambda:len(api('sessions')['sessions'])==6)
            s=api('sessions',search='Friendly')['sessions'][0]
            assert s['org']==dict(name='Friendly',group='Release',labels=['urgent','API'],pinned=True)
            assert not s['queue']
            action('queue',400,id=local,native=A,prompt='disabled')
        finally:stop(p)
        p=start(root,live=True)
        try:
            wait(lambda:len(api('sessions')['sessions'])==6)
            assert api('details',id=default)['account']['email']=='default@example.com'
            assert api('details',id=other)['account']['email']=='second@example.com'
        finally:stop(p)
        print('Tyrant smoke checks passed')

if __name__=='__main__':main()

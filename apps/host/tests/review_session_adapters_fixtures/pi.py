"""Local provider peer. The Rust harness and its bridge, index and VM are real."""
import fcntl
import json
import os
from pathlib import Path
import socket
import sys
import uuid

home = Path(__file__).resolve().parent
mode = (home / 'case').read_text()
live = (home / 'provider-live').open('a+')
fcntl.flock(live, fcntl.LOCK_EX | fcntl.LOCK_NB)
log = home / 'log'
cwd = Path.cwd()
bridge = os.environ['SAKTI_LIFECYCLE_SOCKET']
session = Path(sys.argv[sys.argv.index('--session') + 1])
instructions = Path(sys.argv[sys.argv.index('--system-prompt') + 1]).read_text()
assert '--no-builtin-tools' in sys.argv and '--no-context-files' in sys.argv
assert os.environ['SAKTI_PI_CONFIGURED_API_KEY'] == 'fixture-only'
assert 'fixture-only' not in instructions
assert 'Stable independent review' in instructions and 'sakti_codemode' in instructions
assert cwd.name.startswith('verify-session-') and not list(cwd.iterdir())
history = [json.loads(row) for row in session.read_text().splitlines()] if session.is_file() else []
loaded = bool(history)
sid = history[0]['id'] if loaded else str(uuid.uuid4())
if loaded:
    assert history[0]['cwd'] == str(cwd)
else:
    history.append({'type':'session','version':3,'id':sid,'cwd':str(cwd)})
model = {'provider':'fixture','id':'review','name':'Review'}
def record(kind, **v):
    with log.open('a') as f:
        f.write(json.dumps(dict(kind=kind, loaded=loaded, bridge=bridge, sid=sid, **v))+'\n')
def emit(**obj):
    print(json.dumps(obj), flush=True)
def call(method, params):
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as s:
        s.connect(bridge)
        with s.makefile('rwb', buffering=0) as f:
            def put(**v):
                f.write((json.dumps({'jsonrpc':'2.0', **v})+'\n').encode())
            put(id=1,method='initialize',params={'protocolVersion':'2025-06-18','clientInfo':{'name':'sakti-pi','version':'1'},'capabilities':{}})
            assert 'result' in json.loads(f.readline())
            put(method='notifications/initialized')
            put(id=2,method=method,params=params)
            return json.loads(f.readline())['result']
record('spawn',pid=os.getpid())
for line in sys.stdin:
    r = json.loads(line)
    m = r['type']
    v = {}
    if m == 'get_available_models':
        v = {'models':[model]}
    elif m == 'set_auto_compaction':
        assert r['enabled']
    elif m == 'set_model':
        assert (r['provider'],r['modelId']) == ('fixture','review')
    elif m == 'get_state':
        names = [d['name'] for d in call('tools/list',{})['tools']]
        assert names == ['sakti_codemode']
        if mode != 'no-bridge':
            call('_sakti/ready',{'names':names})
        v = {'model':model,'autoCompactionEnabled':mode != 'bad-state','isCompacting':False,'isStreaming':False,
             'pendingMessageCount':0,'sessionFile':str(session),'sessionId':str(uuid.uuid4()) if mode=='bad-id' else sid}
    elif m == 'get_session_stats':
        v = {'sessionId':sid,'contextUsage':{'tokens':100,'contextWindow':10000}}
    elif m == 'prompt':
        assert r['message'] == 'Read the frozen file.'
        record('prompt', message=r['message'])
        v = {'disposition':'started'}
    else:
        assert m == 'set_auto_retry'
    emit(type='response',command=m,id=r['id'],success=True,data=v)
    if m != 'prompt':
        continue
    emit(type='tool_execution_start',toolName='sakti_codemode')
    result=call('tools/call',{'name':'sakti_codemode','arguments':{'label':'Read pinned evidence','code':"return await read({path:'pinned.txt'});"}})
    assert result['structuredContent']['status']=='completed' and 'sealed' in result['content'][0]['text']
    record('read')
    if mode=='lost':
        sys.exit(7)
    emit(type='tool_execution_end',toolName='sakti_codemode')
    answer={'role':'assistant','provider':'fixture','model':'review','stopReason':'stop',
            'content':[{'type':'text','text':'Reviewed the frozen evidence.'}]}
    for msg in ({'role':'user','content':r['message']},answer):
        history.append({'type':'message','parentId':history[-1].get('id'),'id':f'{len(history):08x}','message':msg})
    session.write_text(''.join(json.dumps(row)+'\n' for row in history))
    emit(type='message_end',message=answer)
    emit(type='agent_end')
    emit(type='agent_settled')

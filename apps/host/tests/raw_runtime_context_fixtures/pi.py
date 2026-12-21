import json, os, socket, sys, uuid
from pathlib import Path
base=Path(__file__).resolve().parent
def send(v): print(json.dumps(v),flush=True)
def bridge(method,params):
    with socket.socket(socket.AF_UNIX,socket.SOCK_STREAM) as sock:
        sock.connect(os.environ['SAKTI_LIFECYCLE_SOCKET'])
        with sock.makefile('rwb',buffering=0) as io:
            def tx(**v): io.write((json.dumps(dict(jsonrpc='2.0',**v))+'\n').encode())
            tx(id=1,method='initialize',params={'protocolVersion':'2025-06-18','capabilities':{},'clientInfo':{'name':'sakti-pi','version':'1'}})
            assert 'result' in json.loads(io.readline())
            tx(method='notifications/initialized')
            tx(id=2,method=method,params=params)
            return json.loads(io.readline())['result']
models=[{'provider':'local','id':n,'name':'Fixture '+n} for n in ('a','b')]
if '--version' in sys.argv:
    print('0.99.0');sys.exit(0)
if '--system-prompt' in sys.argv:
    assert Path.cwd().name=='plan-cwd'
    assert '--no-builtin-tools' in sys.argv and '--no-context-files' in sys.argv
    session=Path(sys.argv[sys.argv.index('--session')+1])
    old=[json.loads(l) for l in session.read_text().splitlines()] if session.exists() else []
    restored=bool(old)
    sid=old[0]['id'] if old else str(uuid.uuid4())
    history=old or [{'type':'session','version':3,'id':sid,'cwd':str(Path.cwd())}]
model=models[0]
for line in sys.stdin:
    r=json.loads(line); method=r['type']; data={}
    if method=='get_available_models':data={'models':models}
    elif method=='set_auto_retry':assert r['enabled'] is False
    elif method=='set_auto_compaction':assert r['enabled'] is True
    elif method=='set_model':model=next(m for m in models if m['id']==r['modelId'])
    elif method=='get_state':
        if (base/'preoffer-stop').exists():sys.exit(7)
        assert [x['name'] for x in bridge('tools/list',{})['tools']]==['sakti_codemode']
        bridge('_sakti/ready',{'names':['sakti_codemode']})
        data={'model':model,'sessionId':sid,'sessionFile':str(session),'pendingMessageCount':0,
              'isStreaming':False,'isCompacting':False,'autoCompactionEnabled':True}
    elif method=='get_session_stats': data={'sessionId':sid}
    elif method=='prompt':
        msg=r['message']
        with (base/'captain-log').open('a') as f:f.write(json.dumps([sid,restored,model['id'],msg])+'\n')
        data={'disposition':'started'}
    elif method=='abort': sys.exit(0)
    else:raise AssertionError(r)
    send({'type':'response','id':r['id'],'command':method,'success':True,'data':data})
    if method=='prompt':
        script="return await project.list({});"
        res=bridge("tools/call",{"name":"sakti_codemode","arguments":{"code":script}})
        assert not res["isError"]
        send({"type":"message_update","assistantMessageEvent":{"type":"text_delta","delta":"ack "+model["id"]}})
        response='ack '+model['id']
        ans={'role':'assistant','provider':'local','model':model['id'],'stopReason':'stop','content':[{'type':'text','text':response}]}
        for entry in ({'role':'user','content':[{'type':'text','text':msg}]},ans):
            history.append({'type':'message','id':f'{len(history):08x}','parentId':history[-1].get('id'),'message':entry})
        session.write_text(''.join(json.dumps(item)+'\n' for item in history))
        send({'type':'message_end','message':ans})
        send({'type':'agent_end'})
        send({'type':'agent_settled'})

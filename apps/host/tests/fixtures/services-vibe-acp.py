#!/usr/bin/env python3
"""Deterministic ACP peer for the assembled services smoke test, without credentials."""
import json
import sys

def send(value):
    print(json.dumps(value), flush=True)

for line in sys.stdin:
    request = json.loads(line)
    method = request.get('method')
    ident = request.get('id')
    if method == 'initialize':
        result = {'protocolVersion': 1}
    elif method == 'session/new':
        result = {'sessionId': 'services-test'}
    elif method == 'session/prompt':
        text = '\n'.join(block.get('text', '') for block in request['params']['prompt'])
        if 'Decide whether this completed Plan exchange' in text:
            projects = json.JSONDecoder().raw_decode(text.split('\nProjects: ', 1)[1])[0]
            selected = [{'project_id': p['project_id'], 'base_branch': p['base_branch']} for p in projects if p['base_branch']]
            answer = json.dumps({'brief': {'title': 'Service smoke Mission', 'objective': 'Implement a shared API and Client change.', 'constraints': [], 'acceptance_criteria': ['Both Projects pass the shared check.'], 'exploration_ids': []}, 'projects': selected, 'leader_selection': None}) if selected else 'null'
        elif "You are this Mission's Leader in Specify" in text:
            answer = 'Specify started with the approved brief. Which API response should the Client display?'
        else:
            answer = 'The requested shared feature is ready to scope into a Mission.'
        send({'jsonrpc': '2.0', 'method': 'session/update', 'params': {'sessionId': 'services-test', 'update': {'sessionUpdate': 'agent_message_chunk', 'content': {'type': 'text', 'text': answer}}}})
        result = {'stopReason': 'end_turn'}
    else:
        continue
    send({'jsonrpc': '2.0', 'id': ident, 'result': result})

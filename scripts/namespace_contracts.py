"""Generate v2 without altering historical v1 expectations."""
from pathlib import Path
import json
base=Path(__file__).resolve().parents[1]/'contracts'
for old in (base/'v1/cases').glob('*.json'):
    new=base/'v2/cases'/old.name
    new.parent.mkdir(parents=True,exist_ok=True)
    text=old.read_text().replace('.config/openagentinbox','.config/ac.zeo.openagentinbox.cli')
    if 'worker-' in old.name:
        text=text.replace('openagentinbox-onboard-',r'ac\\.zeo\\.openagentinbox\\.onboard\\.')
        if 'linux' in old.name:
            text=text.replace(r'\\[Service\\]\nExecStart=',r'\\[Service\\]\nType=exec\nExecStart=')
            text=text.replace('systemctl --user enable --now ${unit}',r'systemctl --user enable ${unit}\nsystemctl --user restart ${unit}')
    json.loads(text)
    new.write_text(text)

# Product processes may never invoke a service manager.
for old in (base/'v2/cases').glob('*.json'):
    new=base/'v3/cases'/old.name
    new.parent.mkdir(parents=True,exist_ok=True)
    case=json.loads(old.read_text().replace('.config/ac.zeo.openagentinbox.cli','.config/ac.zeo/openagentinbox'))
    if 'worker-' in old.name:
        case['about']='Nonlinear owns worker activation. Refuse before calling a service manager or making a pairing request.'
        case['steps']=[case['steps'][0], {'run':['onboard','${origin}','--install-worker'],'exit':1,'stderr_has':'Nonlinear'},
                       {'file':'service-manager.log','absent':True}]
    for step in case['steps']:
        cmd=step.get('run',[])
        if cmd==['notify','serve','refresh'] or (cmd[:1]==['onboard'] and len(cmd)==3 and cmd[-1]=='--install-worker'):
            for field in ['answers','requests','stdout']:step.pop(field,None)
            step.update(exit=1,stderr_has='Nonlinear')
    if 'serve-service' in old.name:case['about']='Refuse every host lifecycle action without modifying existing units.'
    new.write_text(json.dumps(case,indent=1,ensure_ascii=False)+'\n')

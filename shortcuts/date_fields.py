"""Encode Shortcuts date fields as one-token strings, not variable pickers."""

def date_fields(actions, *, repair=False):
    outputs = {}
    checked = []
    for action in actions:
        kind = action['WFWorkflowActionIdentifier'].removeprefix('is.workflow.actions.')
        p = action.get('WFWorkflowActionParameters', {})
        fields = {}
        if kind == 'gettimebetweendates':
            fields = {'WFTimeUntilFromDate': 'started', 'WFInput': 'ended'}
        elif kind == 'adjustdate':
            fields = {'WFDate': 'started'}
        elif kind == 'conditional' and 'WFDate' in p:
            fields = {'WFDate': 'started' if len(checked) == 1 else 'deadline'}
        for key, name in fields.items():
            value = p[key]
            if repair and value['WFSerializationType'] == 'WFTextTokenAttachment':
                value = p[key] = {
                    'WFSerializationType': 'WFTextTokenString',
                    'Value': {'string': '\ufffc', 'attachmentsByRange': {'{0, 1}': value['Value']}}
                }
            if value['WFSerializationType'] != 'WFTextTokenString':
                raise ValueError(f'{kind}.{key}: missing date token string')
            token = value['Value']
            refs = token['attachmentsByRange']
            if token['string'] != '\ufffc' or list(refs) != ['{0, 1}']:
                raise ValueError(f'{kind}.{key}: invalid date placeholder')
            ref = refs['{0, 1}']
            if (ref.get('Type') != 'ActionOutput' or ref.get('OutputName') != name
                    or not outputs.get(name) or ref.get('OutputUUID') != outputs[name]):
                raise ValueError(f'{kind}.{key}: invalid reference to {name}')
            checked.append(name)
        if p.get('CustomOutputName'):
            outputs[p['CustomOutputName']] = p.get('UUID')
    return checked

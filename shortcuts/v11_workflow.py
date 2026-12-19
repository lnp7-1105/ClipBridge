"""Offline contract and synthetic execution model for the v1.1 Shortcut."""
from __future__ import annotations

import hashlib
import plistlib
import re
import uuid
from pathlib import Path

BASE = "https://cb.381617.xyz:8443/pilot/v2/"
TITLE = "剪桥临传 1.1"


def prepare(workflow: dict) -> dict:
    workflow = dict(workflow)
    workflow["WFWorkflowName"] = TITLE
    workflow["WFWorkflowTypes"] = []
    workflow["WFWorkflowClientVersion"] = "5037.0.17"
    workflow["WFWorkflowIcon"]["WFWorkflowIconStartColor"] = 463140863
    actions = workflow["WFWorkflowActions"]
    # All inputs use explicit references. Drop Cherri's unused branch outputs.
    actions[:] = [a for a in actions if _kind(a) != "nothing"]
    _repair_groups(actions)
    assert actions[0]["WFWorkflowActionIdentifier"] == "is.workflow.actions.file.select"
    actions[0]["WFWorkflowActionIdentifier"] = "is.workflow.actions.file"
    workflow["WFWorkflowImportQuestions"] = [dict(
        ActionIndex=0, Category="Parameter", ParameterKey="WFFile",
        Text="请选择「我的 iPhone」中最新下载的 iphone.access 文件。不要输入授权正文。",
    )]
    check_v11(actions)
    return workflow


def _repair_groups(actions: list[dict]) -> None:
    open_groups: list[str] = []
    for index, action in enumerate(actions):
        params = action.get("WFWorkflowActionParameters", {})
        if "GroupingIdentifier" not in params:
            continue
        assert action["WFWorkflowActionIdentifier"] == "is.workflow.actions.conditional"
        mode = params["WFControlFlowMode"]
        assert mode in (0, 1, 2)
        if mode == 0:
            open_groups.append(str(uuid.uuid5(uuid.NAMESPACE_URL, f"clipbridge-v11/group/{index}")))
        assert open_groups
        params["GroupingIdentifier"] = open_groups[-1]
        if mode == 2:
            open_groups.pop()
            params["UUID"] = str(uuid.uuid5(uuid.NAMESPACE_URL, f"clipbridge-v11/end/{index}"))
    assert not open_groups


def _kind(action: dict) -> str:
    return action["WFWorkflowActionIdentifier"].removeprefix("is.workflow.actions.")


def _references(value):
    if isinstance(value, dict):
        if value.get("WFSerializationType") == "WFTextTokenAttachment":
            inner = value.get("Value", {})
            if isinstance(inner, dict) and "OutputUUID" in inner:
                yield inner
        elif value.get("WFSerializationType") == "WFTextTokenString":
            for ref in value.get("Value", {}).get("attachmentsByRange", {}).values():
                yield ref
        for child in value.values():
            yield from _references(child)
    elif isinstance(value, list):
        for child in value:
            yield from _references(child)


def _token_name(value):
    refs = list(_references(value))
    assert len(refs) == 1
    return refs[0]["OutputName"]


def _body(action: dict) -> dict:
    params = action["WFWorkflowActionParameters"]
    assert params["WFHTTPBodyType"] == "JSON"
    items = params["WFJSONValues"]["Value"]["WFDictionaryFieldValueItems"]
    result = {}
    for item in items:
        result[item["WFKey"]["Value"]["string"]] = _token_name(item["WFValue"])
    return result


def check_v11(actions: list[dict]) -> None:
    """Check the compiled action graph and its data flow contract."""
    kinds = [_kind(action) for action in actions]
    params = [action.get("WFWorkflowActionParameters", {}) for action in actions]
    allowed = {"file", "file.select", "detect.text", "text.match", "conditional", "exit",
               "nothing", "getclipboard", "count", "getitemtype", "hash", "number",
               "setvariable", "downloadurl", "detect.dictionary", "getvalueforkey", "setclipboard"}
    assert set(kinds) <= allowed
    assert kinds[0] == "file" and kinds.count("file") == 1
    assert kinds.count("downloadurl") == 5
    routes = [p["WFURL"] for k, p in zip(kinds, params) if k == "downloadurl"]
    assert routes == [BASE + route for route in ("ready", "swap", "ack", "pull", "ack")]
    bodies = [_body(action) for action in actions if _kind(action) == "downloadurl"]
    assert bodies == [{}, {"session": "session", "text": "before"},
                      {"session": "session"}, {"session": "session"}, {"session": "session"}]
    for action in actions:
        if _kind(action) != "downloadurl":
            continue
        p = action["WFWorkflowActionParameters"]
        assert p["WFHTTPMethod"] == "POST"
        fields = p["WFHTTPHeaders"]["Value"]["WFDictionaryFieldValueItems"]
        assert len(fields) == 2
        header = {f["WFKey"]["Value"]["string"]: f["WFValue"] for f in fields}
        assert header["Content-Type"]["Value"] == {"string": "application/json"}
        assert header["Authorization"]["Value"]["string"] == "Bearer \ufffc"
        assert _token_name(header["Authorization"]) == "secret"
        assert all(ref["OutputName"] != "secret" for ref in _references(p["WFJSONValues"]))
    writes = [i for i, kind in enumerate(kinds) if kind == "setclipboard"]
    assert len(writes) == 2
    for index in writes:
        assert params[index]["WFLocalOnly"] is True
        assert index + 1 < len(actions) and kinds[index + 1] == "downloadurl"
        assert params[index + 1]["WFURL"] == BASE + "ack"
    assert sum(p.get("WFControlFlowMode") == 0 for p in params) == sum(p.get("WFControlFlowMode") == 2 for p in params)
    output_uuids, output_names = set(), set()
    for action in actions:
        p = action.get("WFWorkflowActionParameters", {})
        for ref in _references(p):
            assert ref["Type"] == "ActionOutput"
            assert ref["OutputUUID"] in output_uuids and ref["OutputName"] in output_names
        if "UUID" in p:
            assert p["UUID"] not in output_uuids
            output_uuids.add(p["UUID"])
        if p.get("CustomOutputName"):
            output_names.add(p["CustomOutputName"])


def _read(token, outputs, variables=None):
    if variables is None:
        variables = {}
    if not isinstance(token, dict):
        return token
    if token.get("WFSerializationType") == "WFTextTokenAttachment":
        ref = token["Value"]
        if "VariableName" in ref:
            return variables[ref["VariableName"]]
        if "OutputUUID" not in ref and isinstance(ref, dict) and "WFSerializationType" in ref:
            return _read(ref, outputs, variables)
        return outputs[ref["OutputUUID"]]
    if token.get("WFSerializationType") == "WFTextTokenString" or (
        isinstance(token.get("Value"), dict) and "attachmentsByRange" in token["Value"]
    ):
        value = token["Value"]
        text = value.get("string", "")
        refs = list(value.get("attachmentsByRange", {}).values())
        if text == "￼" and len(refs) == 1:
            return outputs[refs[0]["OutputUUID"]]
        for key, ref in value.get("attachmentsByRange", {}).items():
            text = text.replace("￼", str(outputs[ref["OutputUUID"]]), 1)
        return text
    if "Variable" in token:
        ref = token["Variable"]["Value"]
        if "VariableName" in ref:
            return variables[ref["VariableName"]]
        return outputs[ref["OutputUUID"]]
    return token


def _field_body(params, outputs, variables=None):
    result = {}
    for item in params["WFJSONValues"]["Value"]["WFDictionaryFieldValueItems"]:
        result[item["WFKey"]["Value"]["string"]] = _read(item["WFValue"], outputs, variables)
    return result


def simulate(actions, boards, send, identity="a" * 64):
    """Run compiled actions against synthetic clipboard and HTTP callbacks."""
    reads = iter(boards)
    outputs, variables, writes = {}, {}, []
    skip = None
    else_active = set()
    defer_else = set()
    grouped_modes = {}
    for action in actions:
        p = action.get("WFWorkflowActionParameters", {})
        if "GroupingIdentifier" in p:
            grouped_modes.setdefault(p["GroupingIdentifier"], set()).add(p.get("WFControlFlowMode"))
    groups_with_else = {group for group, modes in grouped_modes.items() if 1 in modes}

    def value(token):
        return _read(token, outputs, variables)

    for action in actions:
        kind = _kind(action)
        p = action.get("WFWorkflowActionParameters", {})
        if (skip is None and kind == "conditional" and p.get("WFControlFlowMode") == 1
                and p.get("GroupingIdentifier") in defer_else):
            defer_else.remove(p["GroupingIdentifier"])
            skip = (p["GroupingIdentifier"], 2, True)
            continue
        if skip is not None:
            if kind == "conditional" and p.get("GroupingIdentifier") == skip[0]:
                mode = p.get("WFControlFlowMode")
                if mode == skip[1] and skip[1] == 1:
                    if skip[2]:
                        skip = (skip[0], 2, True)
                    else:
                        skip = None
                        else_active.add(p["GroupingIdentifier"])
                elif mode == skip[1] and skip[1] == 2:
                    skip = None
            continue
        if kind == "conditional" and p.get("WFControlFlowMode") == 2:
            if p.get("GroupingIdentifier") in else_active:
                else_active.remove(p["GroupingIdentifier"])
            continue
        if kind == "conditional":
            mode = p.get("WFControlFlowMode")
            if mode == 1:
                continue
            if mode == 0:
                lhs = value(p["WFInput"]["Variable"])
                rhs = value(p["WFConditionalActionString"]) if "WFConditionalActionString" in p else (
                    value(p["WFNumberValue"]) if "WFNumberValue" in p else None
                )
                passed = {101: not lhs, 100: bool(lhs), 4: lhs == rhs, 5: lhs != rhs}[p["WFCondition"]]
                if not passed:
                    skip = (p["GroupingIdentifier"], 1 if p["GroupingIdentifier"] in groups_with_else else 2, False)
                else:
                    if p["GroupingIdentifier"] in groups_with_else:
                        defer_else.add(p["GroupingIdentifier"])
            continue
        if kind == "exit":
            return writes
        if kind == "nothing":
            continue
        if kind == "file":
            result = identity
        elif kind == "getclipboard":
            result = next(reads)
        elif kind == "count":
            result = len(value(p["Input"]))
        elif kind == "getitemtype":
            item = value(p["WFInput"])
            result = item[0][0] if item else "Nothing"
        elif kind == "detect.text":
            item = value(p["WFInput"])
            result = item[0][1] if isinstance(item, list) and item else item
        elif kind == "text.match":
            pattern = p["WFMatchTextPattern"].replace(r"\z", r"\Z")
            result = re.fullmatch(pattern, str(value(p["text"])) if value(p["text"]) is not None else "")
        elif kind == "hash":
            result = hashlib.sha256(str(value(p["WFInput"])).encode()).hexdigest()
        elif kind == "number":
            result = int(p["WFNumberActionNumber"])
        elif kind == "setvariable":
            variables[p["WFVariableName"]] = value(p["WFInput"])
            continue
        elif kind == "downloadurl":
            result = send(p["WFURL"].removeprefix(BASE), _field_body(p, outputs, variables))
        elif kind == "detect.dictionary":
            result = value(p["WFInput"])
        elif kind == "getvalueforkey":
            result = value(p["WFInput"]).get(p["WFDictionaryKey"], "")
        elif kind == "setclipboard":
            writes.append(value(p["WFInput"]))
            continue
        else:
            raise AssertionError(kind)
        if "UUID" in p:
            outputs[p["UUID"]] = result
    return writes


def board(text, kind="文本"):
    return [(kind, text)]


def load(path: str | Path):
    workflow = plistlib.loads(Path(path).read_bytes())
    actions = workflow["WFWorkflowActions"]
    check_v11(actions)
    return actions

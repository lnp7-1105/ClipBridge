"""Offline contract and synthetic execution model for the v1.0 transfer Shortcut."""
from __future__ import annotations

import hashlib
import plistlib
import re
import uuid
from pathlib import Path

if __package__:
    from .phone_workflow import check_access, check_request, kind as _kind
else:
    from phone_workflow import check_access, check_request, kind as _kind

BASE = "/pilot/v2/"
TITLE = "剪桥临传 1.0"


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


def check_v11(actions: list[dict]) -> None:
    """Check the compiled action graph and its data flow contract."""
    kinds = [_kind(action) for action in actions]
    params = [action.get("WFWorkflowActionParameters", {}) for action in actions]
    allowed = {"file", "detect.text", "text.match", "text.match.getgroup", "conditional", "exit",
               "showresult", "getclipboard", "count", "getitemtype", "hash", "number",
               "setvariable", "downloadurl", "detect.dictionary", "getvalueforkey", "setclipboard"}
    assert set(kinds) <= allowed
    check_access(actions)
    session = {"session": "session"}
    requests = [p for k, p in zip(kinds, params) if k == "downloadurl"]
    assert len(requests) == 5
    for p, route, body in zip(requests, ("ready", "swap", "ack", "pull", "ack"),
                              ({}, {**session, "text": "before"}, session, session, session)):
        check_request(p, BASE + route, body)
    writes = [i for i, kind in enumerate(kinds) if kind == "setclipboard"]
    assert len(writes) == 2
    for index in writes:
        assert params[index]["WFLocalOnly"] is True
        assert index + 1 < len(actions) and kinds[index + 1] == "downloadurl"
        check_request(params[index + 1], BASE + "ack", session)
    assert sum(p.get("WFControlFlowMode") == 0 for p in params) == sum(p.get("WFControlFlowMode") == 2 for p in params)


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
            if "VariableName" in refs[0]:
                return variables[refs[0]["VariableName"]]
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


def simulate(actions, boards, send, identity, *, messages=None, selection=0):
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

    def fields(token):
        return {item["WFKey"]["Value"]["string"]: value(item["WFValue"])
                for item in token["Value"]["WFDictionaryFieldValueItems"]}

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
                if p["WFCondition"] == 99:
                    passed = rhs in lhs
                elif p["WFCondition"] == 2:
                    passed = lhs > rhs
                else:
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
            result = identity.encode() if isinstance(identity, str) else identity
        elif kind == "showresult":
            if messages is not None:
                messages.append(value(p["Text"]))
            continue
        elif kind == "getclipboard":
            result = next(reads)
        elif kind == "count":
            result = len(value(p["Input"]))
        elif kind == "getitemtype":
            item = value(p["WFInput"])
            result = item[0][0] if item else "Nothing"
        elif kind == "detect.text":
            item = value(p["WFInput"])
            if isinstance(item, bytes):
                # Model a permissive text decoder, so byte-changing conversions must fail the hash check.
                codec = "utf-16" if item.startswith((b"\xff\xfe", b"\xfe\xff")) else "utf-8-sig"
                result = item.decode(codec, errors="replace").replace("\r\n", "\n")
            else:
                result = item[0][1] if isinstance(item, list) and item else item
        elif kind == "gettext":
            result = value(p["WFTextActionText"])
        elif kind == "text.match":
            pattern = p["WFMatchTextPattern"].replace(r"\z", r"\Z")
            result = re.search(pattern, str(value(p["text"]) or ""))
        elif kind == "text.match.getgroup":
            result = value(p["matches"]).group(p["WFGroupIndex"])
        elif kind == "hash":
            item = value(p["WFInput"])
            result = hashlib.sha256(item if isinstance(item, bytes) else str(item).encode()).hexdigest()
        elif kind == "number":
            result = int(p["WFNumberActionNumber"])
        elif kind == "setvariable":
            variables[p["WFVariableName"]] = value(p["WFInput"])
            continue
        elif kind == "downloadurl":
            result = send(value(p["WFURL"]), fields(p["WFJSONValues"]), fields(p["WFHTTPHeaders"]))
        elif kind == "detect.dictionary":
            result = value(p["WFInput"])
        elif kind == "getvalueforkey":
            result = value(p["WFInput"]).get(value(p["WFDictionaryKey"]), "")
        elif kind == "choosefromlist":
            result = value(p["WFInput"])[selection] if selection is not None else ""
        elif kind == "detect.number":
            item = value(p["WFInput"])
            result = int(item) if str(item).isdigit() else None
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

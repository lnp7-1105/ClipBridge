"""Shared checks for the two universal iPhone Shortcuts."""
import re


def kind(action):
    return action["WFWorkflowActionIdentifier"].removeprefix("is.workflow.actions.")


def references(value):
    if isinstance(value, dict):
        if "OutputUUID" in value:
            yield value
        for child in value.values():
            yield from references(child)
    elif isinstance(value, list):
        for child in value:
            yield from references(child)


def token_name(value):
    ref, = references(value)
    return ref["OutputName"]


def text_token(value, prefix="", suffix=""):
    assert value["WFSerializationType"] == "WFTextTokenString"
    assert value["Value"]["string"] == prefix + "\ufffc" + suffix
    assert list(value["Value"]["attachmentsByRange"]) == ["{%d, 1}" % len(prefix)]
    return token_name(value)


def check_access(actions):
    kinds = [kind(a) for a in actions]
    params = [a.get("WFWorkflowActionParameters", {}) for a in actions]
    assert kinds[:15] == [
        "file", "detect.text", "hash", "hash", "conditional", "showresult", "exit", "conditional",
        "text.match", "conditional", "showresult", "exit", "conditional",
        "text.match.getgroup", "text.match.getgroup",
    ]
    assert kinds.count("file") == 1 and "WFFile" not in params[0]
    assert [params[i]["CustomOutputName"] for i in (0, 1, 2, 3, 8, 13, 14)] == [
        "authfile", "accessText", "fileHash", "textHash", "checked", "origin", "secret"
    ]
    assert token_name(params[1]["WFInput"]) == "authfile"
    for i, source in [(2, "authfile"), (3, "accessText")]:
        assert params[i]["WFHashType"] == "SHA256" and token_name(params[i]["WFInput"]) == source
    for i, condition, source in [(4, 5, "fileHash"), (9, 101, "checked")]:
        assert params[i]["WFCondition"] == condition and token_name(params[i]["WFInput"]) == source
        assert params[i]["WFControlFlowMode"] == 0 and params[i + 3]["WFControlFlowMode"] == 2
        assert params[i]["GroupingIdentifier"] == params[i + 3]["GroupingIdentifier"]
        assert "重新扫码配对" in params[i + 1]["Text"]
    assert text_token(params[4]["WFConditionalActionString"]) == "textHash"
    assert text_token(params[8]["text"]) == "accessText" and params[8]["WFMatchTextCaseSensitive"]
    pattern = params[8]["WFMatchTextPattern"]
    assert pattern.startswith(r"\A(https://") and pattern.endswith(r"\n([a-f0-9]{64})\z")
    for i in (13, 14):
        assert params[i]["WFGroupIndex"] == i - 12 and token_name(params[i]["matches"]) == "checked"
        assert params[i]["WFGetGroupType"] == "Group At Index"

    outputs = {}
    for action, p in zip(kinds, params):
        for ref in references(p):
            assert ref["Type"] == "ActionOutput"
            assert outputs.get(ref["OutputUUID"]) == ref["OutputName"]
        if "UUID" in p:
            assert p["UUID"] not in outputs
            outputs[p["UUID"]] = p.get("CustomOutputName")
        if action == "showresult":
            assert isinstance(p["Text"], str)
    assert not re.search(r"[a-f0-9]{64}", repr(actions))


def check_request(params, path, body):
    assert text_token(params["WFURL"], suffix=path) == "origin"
    assert params["WFHTTPMethod"] == "POST" and params["WFHTTPBodyType"] == "JSON"
    fields = params["WFHTTPHeaders"]["Value"]["WFDictionaryFieldValueItems"]
    assert len(fields) == 2
    header = {f["WFKey"]["Value"]["string"]: f["WFValue"] for f in fields}
    assert header["Content-Type"]["Value"] == {"string": "application/json"}
    assert text_token(header["Authorization"], prefix="Bearer ") == "secret"
    items = params["WFJSONValues"]["Value"]["WFDictionaryFieldValueItems"]
    assert len(items) == len(body)
    assert {f["WFKey"]["Value"]["string"]: text_token(f["WFValue"]) for f in items} == body
    assert sorted(r["OutputName"] for r in references(params)) == sorted(["origin", "secret", *body.values()])

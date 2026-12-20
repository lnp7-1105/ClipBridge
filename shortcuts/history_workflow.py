"""Build and verify the resident v3 iPhone history shortcut."""
from __future__ import annotations

import plistlib
import re
import uuid
from pathlib import Path

if __package__:
    from .phone_workflow import check_access, check_request, kind as _kind
else:
    from phone_workflow import check_access, check_request, kind as _kind

BASE = "/pilot/v3/"
TITLE = "剪桥历史 1.0"


def prepare(workflow: dict) -> dict:
    workflow = dict(workflow)
    workflow["WFWorkflowName"] = TITLE
    workflow["WFWorkflowTypes"] = []
    workflow["WFWorkflowClientVersion"] = "5037.0.17"
    workflow["WFWorkflowIcon"]["WFWorkflowIconStartColor"] = 463140863
    actions = workflow["WFWorkflowActions"]
    actions[:] = [a for a in actions if _kind(a) != "nothing"]
    _repair_groups(actions)
    assert actions[0]["WFWorkflowActionIdentifier"] == "is.workflow.actions.file.select"
    actions[0]["WFWorkflowActionIdentifier"] = "is.workflow.actions.file"
    workflow["WFWorkflowImportQuestions"] = [dict(
        ActionIndex=0, Category="Parameter", ParameterKey="WFFile",
        Text="请选择「我的 iPhone」中已配对的 iphone.access 文件。不要输入授权正文。",
    )]
    check_history(actions)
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
            open_groups.append(str(uuid.uuid5(uuid.NAMESPACE_URL, f"clipbridge-history/group/{index}")))
        assert open_groups
        params["GroupingIdentifier"] = open_groups[-1]
        if mode == 2:
            open_groups.pop()
            params["UUID"] = str(uuid.uuid5(uuid.NAMESPACE_URL, f"clipbridge-history/end/{index}"))
    assert not open_groups


def check_history(actions: list[dict]) -> None:
    kinds = [_kind(action) for action in actions]
    params = [action.get("WFWorkflowActionParameters", {}) for action in actions]
    assert set(kinds) <= {
        "file", "detect.text", "hash", "text.match", "text.match.getgroup", "conditional",
        "showresult", "exit", "downloadurl", "detect.dictionary", "getvalueforkey", "choosefromlist",
        "detect.number", "getclipboard", "count", "gettext", "setvariable", "getitemtype", "setclipboard",
    }
    check_access(actions)
    requests = [p for k, p in zip(kinds, params) if k == "downloadurl"]
    assert len(requests) == 2
    check_request(requests[0], BASE + "history", {})
    check_request(requests[1], BASE + "recall", {"version": "version"})

    choose = kinds.index("choosefromlist")
    verify = max(i for i, kind in enumerate(kinds[:choose]) if kind == "getvalueforkey")
    assert verify < choose < kinds.index("downloadurl", choose + 1)
    writes = [i for i, kind in enumerate(kinds) if kind == "setclipboard"]
    assert writes == [len(kinds) - 2]
    write = writes[0]
    assert params[write]["WFLocalOnly"] is True
    assert write > kinds.index("downloadurl", choose + 1)
    assert kinds[write - 1] == "conditional"
    recall_index = kinds.index("downloadurl", choose + 1)
    assert any(kind == "getclipboard" for kind in kinds[recall_index + 1:write])
    assert sum(p.get("WFControlFlowMode") == 0 for p in params) == sum(
        p.get("WFControlFlowMode") == 2 for p in params
    )


def load(path: str | Path):
    workflow = plistlib.loads(Path(path).read_bytes())
    actions = workflow["WFWorkflowActions"]
    check_history(actions)
    return workflow


if __name__ == "__main__":
    root = Path(__file__).resolve().parent
    path = root / "dist" / "剪桥历史1.0-unsigned.shortcut"
    workflow = load(path)
    assert workflow["WFWorkflowName"] == TITLE
    assert not re.search(r"[0-9a-f]{64}", repr(workflow))
    print(f"{TITLE}: {len(workflow['WFWorkflowActions'])} actions verified")

"""Exercise the compiled import guard in both Shortcuts, without any network or device access."""
import copy
from pathlib import Path
import plistlib
import unittest

if __package__:
    from .history_workflow import check_history
    from .v11_workflow import check_v11, simulate
else:
    from history_workflow import check_history
    from v11_workflow import check_v11, simulate

DIST = Path(__file__).resolve().parent / "dist"
DOMAIN = ".".join(["a" * 63] * 3 + ["b" * 61])
ORIGIN = "https://clip.example"
SUFFIX = "\n" + "ab" * 32


class UniversalAccess(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.flows = []
        for name, check, route in [
            ("剪桥临传", check_v11, "/pilot/v2/ready"),
            ("剪桥历史", check_history, "/pilot/v3/history"),
        ]:
            workflow = plistlib.loads((DIST / (name + "1.0-unsigned.shortcut")).read_bytes())
            actions = workflow["WFWorkflowActions"]
            check(actions)
            cls.flows.append((workflow, actions, check, route))

    def test_import_only_asks_for_file(self):
        for workflow, actions, _, _ in self.flows:
            question, = workflow["WFWorkflowImportQuestions"]
            self.assertEqual((question["ActionIndex"], question["ParameterKey"]), (0, "WFFile"))
            self.assertIn("iphone.access", question["Text"])
            self.assertNotIn("WFFile", actions[0]["WFWorkflowActionParameters"])
            self.assertEqual(repr(workflow).count("https://"), 1)  # Access regex only.

    def test_origin_and_port_boundaries(self):
        origins = ["https://a.co", "https://0.a-b.example", "https://" + DOMAIN,
                   "https://a." + "z" * 63]
        origins.extend(ORIGIN + ":" + str(port) for port in
                       [1, 80, 442, 444, 4430, 9999, 10000, 59999, 60000, 64999, 65000,
                        65499, 65500, 65529, 65530, 65535])
        for _, actions, _, route in self.flows:
            for origin in origins:
                with self.subTest(route=route, origin=origin):
                    calls = []

                    def send(url, body, headers):
                        calls.append((url, body, headers))
                        return {"error": "stop"}

                    self.assertEqual(simulate(actions, [[]], send, origin + SUFFIX), [])
                    self.assertEqual(calls, [(origin + route, {}, {
                        "Authorization": "Bearer " + SUFFIX[1:], "Content-Type": "application/json",
                    })])

    def test_bad_file_stops_before_clipboard_or_http(self):
        invalid_hosts = [
            "", "localhost", "example.c", "a.a1", "a.123", "a.-com", "a..org", ".a.org",
            "-a.org", "a-.org", "a_b.org", "a.org.", "A.org", "中文.org", "a.傲", "a.İo",
            "a" * 64 + ".org", "a." + "b" * 64, DOMAIN + "b", "127.0.0.1", "[::1]",
            "x@y.org", "a.org/", "a.org/path", "a.org?x", "a.org#x", "a.org%0a",
            "a.org\\evil.org", "a.org\t", "a.org:0", "a.org:01", "a.org:0443",
            "a.org:443", "a.org:+1", "a.org:", "a.org:65536", "a.org:99999", "a.org:100000",
        ]
        valid = ORIGIN + SUFFIX
        invalid = [
            "", SUFFIX[1:], ORIGIN, valid + "\n", valid + "\x00", valid + " ", " " + valid,
            valid[:-1], valid + "a", valid + SUFFIX, valid.replace("\n", "\r\n"),
            valid.replace("\n", "\n\n"), valid.replace("\n", "\r"), valid.replace("\n", "\u2028"),
            valid.replace("https", "http"), valid.replace("https", "HTTPS"), ORIGIN + SUFFIX.upper(),
            valid.encode("utf-8-sig"), valid.encode("utf-16"), b"\xff" + valid.encode(),
        ]
        invalid.extend("https://" + host + SUFFIX for host in invalid_hosts)
        for _, actions, _, route in self.flows:
            for index, content in enumerate(invalid):
                with self.subTest(route=route, case=index):
                    messages = []
                    writes = simulate(actions, [], self.fail, content, messages=messages)
                    self.assertEqual(writes, [])
                    self.assertEqual(len(messages), 1)
                    self.assertIn("重新扫码配对", messages[0])
                    if content == SUFFIX[1:]:
                        self.assertIn("旧版单行", messages[0])

    def test_contract_rejects_substituted_url_reference_even_with_original_name(self):
        for _, actions, check, _ in self.flows:
            altered = copy.deepcopy(actions)
            params = [a.get("WFWorkflowActionParameters", {}) for a in altered]
            url = next(p["WFURL"] for p in params if "WFURL" in p)
            ref, = url["Value"]["attachmentsByRange"].values()
            ref["OutputUUID"] = next(p["UUID"] for p in params if p.get("CustomOutputName") == "secret")
            with self.assertRaises(AssertionError):
                check(altered)


if __name__ == "__main__":
    unittest.main()

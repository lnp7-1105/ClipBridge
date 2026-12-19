// Local, one-shot operator tool for the reviewed portable client. No app entry point.
using System;
using System.Collections.Generic;
using System.IO;
using System.Net;
using System.Net.Http;
using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using System.Web.Script.Serialization;

public static class ClipBridgeDiagnostics {
    const string Expected = "EBAAE01883E1E8F9C2235606E0D1BF966F20471F13C78449D160861285875FB0";
    const string Origin = "https://cb.381617.xyz:8443/pilot/";
    const BindingFlags Instance = BindingFlags.Instance | BindingFlags.NonPublic;
    const BindingFlags Static = BindingFlags.Static | BindingFlags.NonPublic;

    static void Require(bool valid) {
        if (!valid) throw new InvalidDataException();
    }

    const long MaxSafeInteger = 9007199254740991L;
    static long Number(object value, long min, long max) {
        Require(value is int || value is long);
        long number = Convert.ToInt64(value);
        Require(number >= min && number <= max);
        return number;
    }

    static string Label(object value, params string[] labels) {
        Require(value is string && Array.IndexOf(labels, (string)value) >= 0);
        return (string)value;
    }

    internal static string Validate(string raw) {
        // pilot.mjs emits compact ASCII JSON. Reject duplicate keys and escapes
        // by requiring an exact round trip after checking every field.
        Require(raw.Length <= 32768 && !raw.Contains("\\") && !raw.Contains("__type"));
        var codec = new JavaScriptSerializer { MaxJsonLength = 32768, RecursionLimit = 5 };
        var doc = (Dictionary<string, object>)codec.DeserializeObject(raw);
        long elapsed = Number(doc["elapsedMs"], 0, MaxSafeInteger);
        var rows = (object[])doc["events"];
        Require(doc.Count == 2 && rows.Length <= 96);
        var counts = new Dictionary<string, int>();
        long seq = 0, at = 0;
        foreach (Dictionary<string, object> row in rows) {
            seq = Number(row["seq"], seq + 1, MaxSafeInteger);
            at = Number(row["atMs"], at, elapsed);
            Require(elapsed - at < 300000);
            string device = Label(row["device"], "windows", "iphone", "unknown");
            int count;
            counts.TryGetValue(device, out count);
            Require((counts[device] = count + 1) <= 32);
            string auth = Label(row["auth"], "ok", "missing", "malformed", "unrecognized");
            string stage = Label(row["stage"], "ready", "swap", "pull", "ack", "legacy");
            string delivery = Label(row["delivery"], "pending", "finished", "closed");
            int status = (int)Number(row["status"], 0, 599);
            Require(Array.IndexOf(new[] { 0, 200, 400, 401, 405, 413, 415, 429 }, status) >= 0);
            Require((device == "unknown") == (auth != "ok"));
            Require(auth == "ok" || status == 401 || status == 405 || status == 429);
            Require(status != 0 || delivery != "finished");
            Require(status != 200 || stage != "legacy");
            bool flags = status == 200 && (stage == "swap" || stage == "pull");
            Require(row.Count == (flags ? 9 : 7));
            if (flags) Require(row["published"] is bool && row["returned"] is bool);
        }
        string report = codec.Serialize(doc);
        Require(report == raw);
        return report;
    }

    internal static string Query(HttpClient http) {
        using (var post = new HttpRequestMessage(HttpMethod.Post, Origin + "v2/diagnostics")) {
            post.Content = new StringContent("{}", Encoding.UTF8, "application/json");
            post.Headers.Add("X-ClipBridge-Diagnostics", "auth-v1");
            using (var res = http.SendAsync(post).GetAwaiter().GetResult()) {
                if (res.StatusCode != HttpStatusCode.OK)
                    return "HTTP " + (int)res.StatusCode;
                Require(res.Content.Headers.ContentType.MediaType == "application/json" &&
                    res.Headers.CacheControl != null && res.Headers.CacheControl.NoStore);
                return Validate(res.Content.ReadAsStringAsync().GetAwaiter().GetResult());
            }
        }
    }

    internal static Assembly VerifiedClient(string exe) {
        byte[] bytes = File.ReadAllBytes(exe);
        using (var sha = SHA256.Create())
            Require(BitConverter.ToString(sha.ComputeHash(bytes)).Replace("-", "") == Expected);
        return Assembly.Load(bytes);
    }

    internal static IDisposable OpenClient(Assembly app, string folder) {
        var type = app.GetType("ClipBridge.Client", true);
        Require((string)type.GetField("Base", Static).GetRawConstantValue() == Origin);
        var ctor = type.GetConstructor(Instance, null, new[] { typeof(string), typeof(HttpMessageHandler) }, null);
        var load = app.GetType("ClipBridge.Identity", true).GetMethod("Load", Static, null, new[] { typeof(string) }, null);
        string file = Path.Combine(folder, "device.dpapi");
        Require((File.GetAttributes(folder) & FileAttributes.ReparsePoint) == 0 &&
            (File.GetAttributes(file) & FileAttributes.ReparsePoint) == 0);
        // Identity.Load normally creates a missing identity. First lock an
        // existing file, refusing writes, deletion and replacement during Load.
        using (var guard = File.Open(file, FileMode.Open, FileAccess.Read, FileShare.Read)) {
            Require(guard.Length > 0 && guard.Length <= 16384);
            return (IDisposable)ctor.Invoke(new[] { load.Invoke(null, new object[] { folder }), null });
        }
    }

    public static int Read(string exe) {
        string stage = "client build";
        try {
            var app = VerifiedClient(exe);
            stage = "existing Windows identity";
            string local = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
            Require(Path.IsPathRooted(local));
            using (var client = OpenClient(app, Path.Combine(local, "ClipBridge"))) {
                stage = "HTTPS or response validation";
                Require(ServicePointManager.ServerCertificateValidationCallback == null);
                var http = (HttpClient)client.GetType().GetField("http", Instance).GetValue(client);
                string report = Query(http);
                Console.WriteLine(report);
                return report.StartsWith("{", StringComparison.Ordinal) ? 0 : 1;
            }
        } catch {
            Console.WriteLine("Diagnostics unavailable: " + stage);
            return 1;
        }
    }
}

# Offline only. Never invoke Read or the application entry point.
$ErrorActionPreference = 'Stop'
$source = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'Diagnostics.cs') -Raw -Encoding UTF8
$suite = @'
public sealed class DiagnosticTests : HttpMessageHandler {
    const string Empty = "{\"elapsedMs\":0,\"events\":[]}";
    const string Event = "{\"seq\":1,\"atMs\":0,\"stage\":\"swap\",\"device\":\"iphone\",\"auth\":\"ok\"," +
        "\"status\":200,\"delivery\":\"finished\",\"published\":true,\"returned\":false}";
    const string Report = "{\"elapsedMs\":75,\"events\":[" + Event + "]}";
    string response = Empty;
    int requests, status = 200;
    bool noStore = true;

    static void Check(bool ok) {
        if (!ok) throw new Exception("Diagnostic contract failed");
    }
    static void Reject(Action work) {
        try { work(); } catch { return; }
        throw new Exception("Unexpected acceptance");
    }
    protected override System.Threading.Tasks.Task<HttpResponseMessage> SendAsync(
        HttpRequestMessage req, System.Threading.CancellationToken cancel) {
        requests++;
        Check(req.Method == HttpMethod.Post && req.RequestUri.AbsoluteUri ==
            "https://cb.381617.xyz:8443/pilot/v2/diagnostics" &&
            req.Content.Headers.ContentType.MediaType == "application/json" &&
            req.Content.ReadAsStringAsync().Result == "{}" &&
            String.Join("", req.Headers.GetValues("X-ClipBridge-Diagnostics")) == "auth-v1");
        if (status == 0) throw new System.Threading.Tasks.TaskCanceledException("sentinel");
        var res = new HttpResponseMessage((HttpStatusCode)status);
        res.Headers.CacheControl = new System.Net.Http.Headers.CacheControlHeaderValue { NoStore = noStore };
        res.Content = new StringContent(response, Encoding.UTF8, "application/json");
        return System.Threading.Tasks.Task.FromResult(res);
    }
    void CheckRequests() {
        using (var client = new HttpClient(this) { MaxResponseContentBufferSize = 32768 }) {
            Check(ClipBridgeDiagnostics.Query(client) == Empty);
            response = Report;
            Check(ClipBridgeDiagnostics.Query(client) == Report);
            response = "sentinel";
            foreach (int code in new[] { 302, 400, 401, 403, 429, 500 }) {
                status = code;
                Check(ClipBridgeDiagnostics.Query(client) == "HTTP " + code);
            }
            status = 0;
            Reject(() => ClipBridgeDiagnostics.Query(client));
            status = 200;
            response = new string('a', 32769);
            Reject(() => ClipBridgeDiagnostics.Query(client));
            response = Empty;
            noStore = false;
            Reject(() => ClipBridgeDiagnostics.Query(client));
            Check(requests == 11);
        }
    }
    static void CheckSchema() {
        string uptime = Report.Replace("75", "31536000075").Replace("\"atMs\":0", "\"atMs\":31536000000")
            .Replace("\"seq\":1", "\"seq\":2147483650");
        Check(ClipBridgeDiagnostics.Validate(uptime) == uptime);
        foreach (var badTime in new[] { "0", "31536000075.5", "9007199254740992", "\"31536000075\"" })
            Reject(() => ClipBridgeDiagnostics.Validate(uptime.Replace("31536000075", badTime)));
        foreach (string bad in new[] { "sentinel", "null", Report.Replace("iphone", "IPHONE"),
            Report.Replace("iphone", "unknown"), Report.Replace("true", "\"true\""),
            Report.Replace("\"seq\":1", "\"seq\":2,\"seq\":1"),
            Report.Replace("\"seq\":1", "\"secret\":\"sentinel\",\"seq\":1"),
            Report.Replace("finished", "sentinel"), Report.Replace("75", "300000"),
            Report.Replace("200", "401"), Report.Replace(Event, Event + "," + Event) }) {
            Reject(() => ClipBridgeDiagnostics.Validate(bad));
        }
        string missing = "{\"elapsedMs\":85,\"events\":[{\"seq\":1,\"atMs\":50,\"stage\":\"ready\"," +
            "\"device\":\"unknown\",\"auth\":\"missing\",\"status\":401,\"delivery\":\"finished\"}]}";
        Check(ClipBridgeDiagnostics.Validate(missing) == missing);
        var rows = new List<string>();
        foreach (string device in new[] { "windows", "iphone" })
            for (int i = 0; i < 32; ++i)
                rows.Add(Event.Replace("iphone", device).Replace("\"seq\":1", "\"seq\":" + (rows.Count + 1)));
        string full = Report.Replace(Event, String.Join(",", rows));
        Check(ClipBridgeDiagnostics.Validate(full) == full);
        Reject(() => ClipBridgeDiagnostics.Validate(full.Replace("iphone", "windows")));
    }
    public static void Verify(string exe) {
        CheckSchema();
        new DiagnosticTests().CheckRequests();
        var app = ClipBridgeDiagnostics.VerifiedClient(exe);
        string dir = Path.Combine(Path.GetTempPath(), Guid.NewGuid().ToString("N"));
        string file = Path.Combine(dir, "device.dpapi");
        Directory.CreateDirectory(dir);
        try {
            Reject(() => ClipBridgeDiagnostics.OpenClient(app, dir));
            Check(Directory.GetFileSystemEntries(dir).Length == 0);
            File.WriteAllText(file, "sentinel");
            Reject(() => ClipBridgeDiagnostics.VerifiedClient(file));
            Reject(() => ClipBridgeDiagnostics.OpenClient(app, dir));
            var sample = ProtectedData.Protect(new byte[32], null, DataProtectionScope.CurrentUser);
            File.WriteAllBytes(file, sample);
            using (var locked = File.Open(file, FileMode.Open, FileAccess.Read, FileShare.None))
                Reject(() => ClipBridgeDiagnostics.OpenClient(app, dir));
            using (var owner = ClipBridgeDiagnostics.OpenClient(app, dir)) {
                var http = (HttpClient)owner.GetType().GetField("http", BindingFlags.NonPublic |
                    BindingFlags.Instance).GetValue(owner);
                Check(http.Timeout == TimeSpan.FromSeconds(5) && http.MaxResponseContentBufferSize == 32768);
            }
            Check(Directory.GetFileSystemEntries(dir).Length == 1);
            Check(Convert.ToBase64String(sample) == Convert.ToBase64String(File.ReadAllBytes(file)));
        } finally {
            File.Delete(file);
            Directory.Delete(dir);
        }
    }
}
'@
Add-Type -ReferencedAssemblies System.Net.Http.dll,System.Web.Extensions.dll,System.Security.dll -TypeDefinition ($source + [Environment]::NewLine + $suite)
[DiagnosticTests]::Verify((Join-Path (Split-Path $PSScriptRoot -Parent) 'ClipBridge-Text.exe'))
Write-Output 'PASS offline client pin, identity, HTTPS contract, error handling and report schema'

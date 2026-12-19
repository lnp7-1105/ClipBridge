# Launched only by the opt-in Node loopback test. Use the merged EXE with
# synthetic inputs and a private pipe, never the application's entry point.
$ErrorActionPreference = 'Stop'
try {
    Add-Type -ReferencedAssemblies System.Net.Http.dll -TypeDefinition @'
using System;
using System.Net.Http;
using System.Reflection;
using System.Text;
using System.Threading;
using System.Threading.Tasks;

public sealed class TextContract : HttpMessageHandler {
    static string Receive() {
        return Encoding.UTF8.GetString(Convert.FromBase64String(Console.ReadLine()));
    }
    int calls;
    protected override async Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken cancel) {
        var route = new [] { "ready", "swap", "ready", "pull", "ack", "ready", "swap" }[calls++];
        if (request.Method != HttpMethod.Post ||
            request.RequestUri.AbsoluteUri != "https://cb.381617.xyz:8443/pilot/v2/" + route ||
            request.Headers.Authorization.Parameter != "synthetic" ||
            request.Content.Headers.ContentType.MediaType != "application/json") throw new Exception();
        var bytes = await request.Content.ReadAsByteArrayAsync();
        Console.WriteLine(route + " " + Convert.ToBase64String(bytes));
        return new HttpResponseMessage() { Content = new StringContent(Receive(), Encoding.UTF8, "application/json") };
    }
    public void Verify(string path) {
        var type = Assembly.LoadFile(path).GetType("ClipBridge.Client");
        var flags = BindingFlags.NonPublic | BindingFlags.Instance;
        var exchange = type.GetMethod("ExchangeText", flags);
        using (var client = (IDisposable)type.GetConstructors(flags)[0].Invoke(new object[] { "synthetic", this })) {
            string board = Receive(), expected = Receive();
            int writes = 0;
            Func<string> read = () => board;
            Action<string> write = text => { board=text; ++writes; };
            Func<uint> sequence = () => 42;
            foreach (bool pull in new [] { false, true, false }) {
                var job = (Task<string>)exchange.Invoke(client, new object[] { pull, read, write, sequence });
                job.GetAwaiter().GetResult();
                if (calls == 2 ? writes != 0 : (writes != 1 || board != expected)) throw new Exception();
            }
            if (calls != 7) throw new Exception();
        }
    }
}
'@
    $exe = Join-Path (Split-Path $PSScriptRoot -Parent) 'ClipBridge-Text.exe'
    [TextContract]::new().Verify($exe)
    [Console]::WriteLine('ok')
} catch {
    [Console]::Error.WriteLine($_.Exception.GetBaseException().GetType().Name)
    exit 1
}

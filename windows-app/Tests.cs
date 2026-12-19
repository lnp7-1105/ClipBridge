using System;
using System.IO;
using System.Net;
using System.Net.Http;
using System.Diagnostics;
using System.Drawing;
using System.Threading;
using System.Threading.Tasks;
using System.Security.Cryptography;
using System.Windows.Forms;

namespace ClipBridge {
    sealed class Tests : HttpMessageHandler {
        string path, body, reply;
        HttpStatusCode code = HttpStatusCode.OK;
        int calls;
        protected override async Task<HttpResponseMessage> SendAsync(HttpRequestMessage req, CancellationToken ct) {
            calls++;
            Check(req.Method == HttpMethod.Post && req.RequestUri.AbsoluteUri == Client.Base + path);
            Check(req.Headers.Authorization.Scheme == "Bearer" && req.Headers.Authorization.Parameter == "synthetic");
            Check(await req.Content.ReadAsStringAsync() == body);
            return new HttpResponseMessage(code) { Content = new StringContent(reply) };
        }
        static void Check(bool ok) { if (!ok) throw new Exception("check failed"); }
        static async Task Reject(Func<Task> fn) {
            try { await fn(); } catch (Notice) { return; } catch (InvalidDataException) { return; }
            throw new Exception("unexpected success");
        }
        async Task Verify() {
            using (var api = new Client("synthetic",this)) {
                string current = "not a sample", written = null;
                Func<string> read = () => current;
                Action<string> write = s => written=s;
                await Reject(() => api.Exchange(0,false,read,write,()=>1));
                Check(calls == 0);
                current="CB-A";
                path="swap"; body="{\"sample\":\"CB-A\"}"; reply="{\"sample\":\"CB-B\",\"remainingMs\":30000}";
                await api.Exchange(0,false,read,write,()=>1);
                Check(written=="CB-B"); written=null;
                uint rev=0;
                await api.Exchange(0,false,read,write,()=>rev++/2);
                Check(written==null);
                path="pull"; body="{}"; reply="{\"sample\":\"CB-B\",\"remainingMs\":0}";
                await api.Exchange(0,true,read,write,()=>1);
                Check(written==null);
                reply="{\"sample\":\"CB-D\",\"remainingMs\":30000}";
                await Reject(()=>api.Exchange(0,true,read,write,()=>1));
                Check(written==null);
                path="history"; reply="{\"labels\":[\"01 · iPhone · CB-C\"],\"versions\":{\"01 · iPhone · CB-C\":37}}";
                var h=await api.Post(path);
                Check(h.Version(h.labels[0])==37);
                path="recall"; body="{\"version\":37}"; reply="{\"sample\":\"CB-C\",\"remainingMs\":0}";
                await api.Recall(h,h.labels[0],read,write,()=>1);
                Check(written=="CB-C");
                written=null;
                reply="{\"sample\":\"CB-B\",\"remainingMs\":0}";
                var result=await api.Recall(h,h.labels[0],read,write,()=>1);
                Check(written==null && result.Contains("重新打开历史列表"));
                await Reject(()=>api.Exchange(37,false,read,write,()=>1));
                Check(written==null);
                body="{}"; path="pair/invite";
                reply="{\"ticket\":\""+new string('x',32)+"\",\"pin\":\"000123\",\"remainingMs\":90000}";
                var view=await api.Post(path);
                Check(view.pin=="000123");
                using(var image=view.Qr()) Check(image.Width>=250 && image.Width<=340);
                path="pair/revoke"; reply="{\"revoked\":true}";
                Check((await api.Post(path)).revoked);
                code=HttpStatusCode.Unauthorized;
                await Reject(()=>api.Post(path));
                code=HttpStatusCode.Redirect;
                await Reject(()=>api.Post(path));
            }
            Console.WriteLine("Protocol, sample limits, expiry, changed clipboard, QR, history and errors passed");
        }
        static void VerifyIdentity() {
            var dir=Path.Combine(Path.GetTempPath(),Guid.NewGuid().ToString());
            try {
                var a=Identity.Load(dir);
                Check(a.Length==64 && Identity.Load(dir)==a && Identity.Id(a).Length==69);
                var file=Path.Combine(dir,"device.dpapi");
                File.WriteAllBytes(file,new byte[]{1,2,3});
                try { Identity.Load(dir); throw new Exception("corrupt file accepted"); }
                catch(CryptographicException) { Check(new FileInfo(file).Length==3); }
            } finally { if (Directory.Exists(dir)) Directory.Delete(dir,true); }
            Console.WriteLine("Isolated identity creation, reuse and corruption checks passed");
        }
        [STAThread] static void Main() {
            new Tests().Verify().GetAwaiter().GetResult();
            VerifyIdentity();
        }
    }
}

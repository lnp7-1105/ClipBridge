using System;
using System.Drawing;
using System.IO;
using System.Net;
using System.Net.Http;
using System.Threading;
using System.Threading.Tasks;
using System.Web.Script.Serialization;
using System.Windows.Forms;
using System.Collections.Generic;

namespace ClipBridge {
    sealed class TextTests : HttpMessageHandler {
        const string Session = "0123456789abcdef0123456789abcdef";
        readonly JavaScriptSerializer json = new JavaScriptSerializer();
        int calls, probes, writes, reads, receipts;
        uint revision;
        string board, reply, expected;
        bool pull, badSession, changedBeforeSend, changedBeforeWrite, replaceText, lostAck, writeFailed;
        HttpStatusCode code = HttpStatusCode.OK;

        static void Check(bool ok) { if (!ok) throw new Exception("text test failed"); }

        protected override async Task<HttpResponseMessage> SendAsync(HttpRequestMessage req, CancellationToken ct) {
            Check(req.Method == HttpMethod.Post && req.Headers.Authorization.Parameter == "synthetic");
            var fields = json.Deserialize<Dictionary<string,object>>(await req.Content.ReadAsStringAsync());
            string answer;
            if (req.RequestUri.AbsoluteUri == Client.Base + "v2/ready") {
                ++probes;
                Check(fields.Count == 0);
                if (changedBeforeSend) ++revision;
                answer = json.Serialize(new { session = badSession ? "invalid" : Session });
            } else if (req.RequestUri.AbsoluteUri == Client.Base + "v2/ack") {
                ++receipts;
                Check(writes==receipts && fields.Count==1 && (string)fields["session"]==Session);
                if (lostAck) throw new HttpRequestException();
                answer = json.Serialize(new { accepted=true });
            } else {
                ++calls;
                Check(req.RequestUri.AbsoluteUri == Client.Base + (pull ? "v2/pull" : "v2/swap"));
                Check((string)fields["session"] == Session);
                Check(fields.Count == (pull ? 1 : 2));
                if (!pull) Check((string)fields["text"] == expected);
                if (changedBeforeWrite) ++revision;
                if (replaceText) board="new local value";
                answer = reply;
            }
            return new HttpResponseMessage(code) { Content = new StringContent(answer) };
        }

        Task<string> Run(Client client) {
            expected = board;
            return client.ExchangeText(pull, () => { ++reads; return board; }, s => {
                if (writeFailed) throw new IOException();
                writes++;
                board=s;
            }, () => revision);
        }

        async Task Reject(Client client) {
            int old = writes;
            try { await Run(client); }
            catch (Notice) { Check(writes==old); return; }
            catch (InvalidDataException) { Check(writes==old); return; }
            throw new Exception("invalid text flow accepted");
        }

        async Task Verify() {
            using (var client = new Client("synthetic", this)) {
                string emoji = String.Concat(System.Linq.Enumerable.Repeat("🌉",1000));
                string special = " 中文 \"quoted\" \\ / \r\n\u2028e\u0301 👩🏽‍💻\t ";
                foreach (string invalid in new string[] {null,"","bad\0value","\ud800","\udfff","a\ud800b",
                    new string('x',1001),emoji+"x"}) {
                    board=invalid;
                    await Reject(client);
                }
                Check(probes==0 && calls==0);
                board=special;
                badSession=true;
                await Reject(client);
                badSession=false;
                foreach (var failure in new [] {HttpStatusCode.BadRequest,HttpStatusCode.Redirect,HttpStatusCode.Unauthorized}) {
                    code=failure;
                    await Reject(client);
                }
                code=HttpStatusCode.OK;
                changedBeforeSend=true;
                await Run(client);
                Check(calls==0 && writes==0);
                changedBeforeSend=false;
                reply=json.Serialize(new { text=emoji, published=true });
                Check((await Run(client)).Contains("已发送并接收"));
                Check(calls==1 && writes==1 && receipts==1 && board==emoji);
                reply=json.Serialize(new { text=special, published=true });
                changedBeforeWrite=true;
                await Run(client);
                Check(writes==1 && board==emoji);
                changedBeforeWrite=false;
                replaceText=true;
                await Run(client);
                Check(writes==1 && board=="new local value");
                replaceText=false;
                reply=json.Serialize(new { text="", published=true });
                Check((await Run(client)).Contains("已发送") && writes==1);
                reply=json.Serialize(new { text="", published=false });
                Check((await Run(client)).Contains("未重复发送") && writes==1);
                foreach (var malformed in new [] {"{}", "{\"text\":\"abc\"}", "{\"published\":true}",
                    json.Serialize(new { text="bad\0value", published=true }),
                    json.Serialize(new { text=emoji+"x", published=true })}) {
                    reply=malformed;
                    await Reject(client);
                }
                pull=true;
                int old=reads;
                reply=json.Serialize(new { text=special, published=true });
                await Reject(client);
                reply=json.Serialize(new { text=special, published=false });
                Check((await Run(client)).Contains("已接收"));
                Check(writes==2 && receipts==2 && board==special && reads==old);
                changedBeforeWrite=true;
                await Run(client);
                Check(writes==2 && receipts==2 && reads==old);
                changedBeforeWrite=false;
                writeFailed=true;
                try { await Run(client); throw new Exception("write failure ignored"); }
                catch (IOException) { Check(writes==2 && receipts==2); }
                writeFailed=false;
                lostAck=true;
                Check((await Run(client)).Contains("未确认收取"));
                Check(writes==3 && receipts==3 && reads==old);
            }
        }

        [STAThread] static void Main(string[] args) {
            new TextTests().Verify().GetAwaiter().GetResult();
            var data=App.TemporaryBoard("test 临传");
            Check(data.GetText(TextDataFormat.UnicodeText)=="test 临传");
            Check(data.GetDataPresent("ExcludeClipboardContentFromMonitorProcessing",false));
            Console.WriteLine("Text, session, send, receive, change protection and clipboard history marker passed");
            if (args.Length == 1) {
                Application.EnableVisualStyles();
                using (var app = new App(null, "synthetic", true)) {
                    app.ShowInTaskbar=false;
                    app.StartPosition=FormStartPosition.Manual;
                    app.Location=new Point(-32000,-32000);
                    app.Opacity=0;
                    app.Show();
                    app.Refresh();
                    using (var bmp = new Bitmap(app.Width,app.Height)) {
                        app.DrawToBitmap(bmp, new Rectangle(Point.Empty, bmp.Size));
                        bmp.Save(args[0], System.Drawing.Imaging.ImageFormat.Png);
                    }
                    app.Close();
                }
            }
        }
    }
}

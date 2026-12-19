using System;
using System.IO;
using System.Text;
using System.Runtime.Serialization;
using System.Runtime.Serialization.Json;
using System.Net;
using System.Net.Http;
using System.Net.Http.Headers;
using System.Security.Cryptography;
using System.Collections.Generic;
using System.Globalization;
using System.Text.RegularExpressions;
using System.Threading.Tasks;
using System.Diagnostics;
using System.Drawing;
using QRCoder;

namespace ClipBridge {
    internal sealed class Notice : Exception {
        internal Notice(string message) : base(message) {}
    }

    internal static class Identity {
        static string Hex(byte[] bytes) { return BitConverter.ToString(bytes).Replace("-", "").ToLowerInvariant(); }
        internal static string Id(string secret) {
            using (var sha = SHA256.Create()) return "cbw1-" + Hex(sha.ComputeHash(Encoding.ASCII.GetBytes(secret)));
        }
        internal static string Load(string directory) {
            Directory.CreateDirectory(directory);
            string file = Path.Combine(directory, "device.dpapi");
            if (!File.Exists(file)) {
                var key = new byte[32];
                using (var rng = RandomNumberGenerator.Create()) rng.GetBytes(key);
                var encrypted = ProtectedData.Protect(key, null, DataProtectionScope.CurrentUser);
                Array.Clear(key, 0, key.Length);
                using (var stream = new FileStream(file, FileMode.CreateNew, FileAccess.Write, FileShare.None)) {
                    stream.Write(encrypted, 0, encrypted.Length);
                    stream.Flush(true);
                }
            }
            var raw = ProtectedData.Unprotect(File.ReadAllBytes(file), null, DataProtectionScope.CurrentUser);
            if (raw.Length != 32) throw new CryptographicException();
            try { return Hex(raw); } finally { Array.Clear(raw, 0, raw.Length); }
        }
    }

    [DataContract]
    internal sealed class Reply {
        [DataMember] public string sample;
        [DataMember] public string session;
        [DataMember] public string text;
        [DataMember] public bool? published;
        [DataMember] public bool accepted;
        [DataMember] public int remainingMs;
        [DataMember] public string ticket;
        [DataMember] public string pin;
        [DataMember] public bool revoked;
        [DataMember] public string[] labels;
        [DataMember] public Dictionary<string,long> versions;

        internal long Version(string label) {
            long version;
            if (label == null || !Regex.IsMatch(label, @"\A[0-9]{2} · (Windows|iPhone) · CB-[ABC]\z") ||
                versions == null || !versions.TryGetValue(label, out version) || version < 1 || version > 9999999999999L)
                throw new InvalidDataException();
            return version;
        }

        internal Bitmap Qr() {
            if (ticket == null || !Regex.IsMatch(ticket, @"\A[A-Za-z0-9_-]{32}\z") ||
                pin == null || !Regex.IsMatch(pin, @"\A[0-9]{6}\z") || remainingMs < 1 || remainingMs > 90000)
                throw new InvalidDataException();
            using (var generator = new QRCodeGenerator())
            using (var data = generator.CreateQrCode(Client.Base + "pair#" + ticket, QRCodeGenerator.ECCLevel.M))
            using (var qr = new QRCode(data)) return qr.GetGraphic(7);
        }
    }

    [DataContract]
    internal sealed class TextRequest {
        [DataMember] public string session;
        [DataMember(EmitDefaultValue=false)] public string text;

        internal string Json() {
            using (var stream = new MemoryStream()) {
                new DataContractJsonSerializer(typeof(TextRequest)).WriteObject(stream, this);
                return Encoding.UTF8.GetString(stream.ToArray());
            }
        }
    }

    internal sealed class Client : IDisposable {
        internal const string Base = "https://cb.381617.xyz:8443/pilot/";
        readonly HttpClient http;
        internal Client(string secret, HttpMessageHandler handler = null) {
            http = new HttpClient(handler ?? new HttpClientHandler { AllowAutoRedirect = false, UseCookies = false });
            http.Timeout = TimeSpan.FromSeconds(5);
            http.MaxResponseContentBufferSize = 32768;
            http.DefaultRequestHeaders.Authorization = new AuthenticationHeaderValue("Bearer", secret);
        }
        public void Dispose() { http.Dispose(); }

        internal async Task<Reply> Post(string route, string json = "{}") {
            using (var body = new StringContent(json, Encoding.UTF8, "application/json"))
            using (var res = await http.PostAsync(Base + route, body)) {
                if (res.StatusCode == HttpStatusCode.Unauthorized)
                    throw new Notice("此电脑尚未登记，或联调会话已结束。");
                if ((int)res.StatusCode == 429) throw new Notice("请求过于频繁，请稍后再试。");
                if (route == "v2/ready" && res.StatusCode == HttpStatusCode.BadRequest)
                    throw new Notice("服务端未开启五分钟临传，未发送剪贴板内容。");
                if (res.StatusCode != HttpStatusCode.OK) throw new InvalidDataException();
                var settings = new DataContractJsonSerializerSettings { UseSimpleDictionaryFormat = true, MaxItemsInObjectGraph = 256 };
                var reader = new DataContractJsonSerializer(typeof(Reply), settings);
                using (var stream = await res.Content.ReadAsStreamAsync()) return (Reply)reader.ReadObject(stream);
            }
        }

        internal static bool ShortText(string value) {
            if (String.IsNullOrEmpty(value) || value.Length > 2000) return false;
            int count = 0;
            for (int i = 0; i < value.Length; ++i) {
                if (++count > 1000 || value[i] == '\0') return false;
                if (Char.IsSurrogate(value[i])) {
                    if (!Char.IsSurrogatePair(value, i)) return false;
                    ++i;
                }
            }
            return true;
        }

        internal async Task<string> ExchangeText(bool pull, Func<string> read, Action<string> write, Func<uint> sequence) {
            uint revision = sequence();
            string before = pull ? null : read();
            if (!pull && !ShortText(before)) throw new Notice("请先复制 1 至 1000 个字符的文本。");
            if (sequence() != revision) throw new Notice("剪贴板已变化，未发送。");
            // Request a single-use permit for this device without clipboard contents.
            var hello = await Post("v2/ready");
            if (hello == null || !Regex.IsMatch(hello.session ?? "", @"\A[a-f0-9]{32}\z"))
                throw new Notice("未确认临传会话，未发送剪贴板内容。");
            if ((!pull && read() != before) || sequence() != revision)
                return "剪贴板已变化，未发送。";
            var request = new TextRequest { session=hello.session, text=before };
            var data = await Post(pull ? "v2/pull" : "v2/swap", request.Json());
            if (data == null || !data.published.HasValue || (pull && data.published.Value))
                throw new InvalidDataException();
            if (data.text == "") {
                if (data.published.Value) return "已发送，5 分钟内可接收。对端没有新内容。";
                return pull ? "对端没有可接收的新内容。" : "内容未变化，未重复发送。对端没有新内容。";
            }
            if (!ShortText(data.text)) throw new InvalidDataException();
            if ((!pull && read() != before) || sequence() != revision)
                return "剪贴板已变化，保留了新内容。";
            write(data.text);
            // Only a completed local write can acknowledge delivery. Never resend
            // the original clipboard value, even if the acknowledgement is lost.
            const string unconfirmed = "剪贴板已更新，服务端未确认收取。下次可能再次收到同一条。";
            try {
                var receipt = new TextRequest { session=hello.session };
                var ack = await Post("v2/ack", receipt.Json());
                if (ack == null || !ack.accepted) return unconfirmed;
            } catch { return unconfirmed; }
            return data.published.Value ? "已发送并接收，剪贴板已更新。" : "已接收，剪贴板已更新。";
        }

        internal static bool Allowed(string text) { return text == "CB-A" || text == "CB-B" || text == "CB-C"; }
        internal Task<string> Recall(Reply history, string label, Func<string> read, Action<string> write, Func<uint> sequence) {
            long version = history.Version(label);
            // Version numbers restart with each session. The validated label includes the full sample.
            return Exchange(version, false, read, write, sequence, label.Substring(label.Length - 4));
        }
        internal async Task<string> Exchange(long version, bool pull, Func<string> read, Action<string> write, Func<uint> sequence, string expected = null) {
            if (version < 0 || version > 9999999999999L || (version > 0 && !Allowed(expected))) throw new InvalidDataException();
            uint revision = sequence();
            string before = read();
            if (!Allowed(before) || sequence() != revision) throw new Notice("请先复制一条样例，原剪贴板会被替换。");
            bool recall = version > 0;
            var elapsed = Stopwatch.StartNew();
            long start = DateTime.UtcNow.Ticks;
            var data = recall ? await Post("recall", "{\"version\":" + version.ToString(CultureInfo.InvariantCulture) + "}") :
                pull ? await Post("pull") : await Post("swap", "{\"sample\":\"" + before + "\"}");
            if (data.sample == "" && !recall) return "操作已完成，没有新内容需要写入。";
            if (!Allowed(data.sample)) throw new InvalidDataException();
            if (recall && data.sample != expected) return "历史记录已变化，请重新打开历史列表。剪贴板保持原样。";
            if (read() != before || sequence() != revision) return "剪贴板已变化，保留了新内容。";
            if (!recall && (data.remainingMs > 30000 || data.remainingMs <= elapsed.ElapsedMilliseconds ||
                DateTime.UtcNow.Ticks - start >= data.remainingMs * TimeSpan.TicksPerMillisecond))
                return "回复已过期，剪贴板保持原样。";
            write(data.sample);
            return recall ? "已回取到当前电脑。" : "已写入联调样例。";
        }
    }
}

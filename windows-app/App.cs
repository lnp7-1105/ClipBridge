using System;
using System.IO;
using System.Drawing;
using System.Windows.Forms;
using System.Net;
using System.Threading.Tasks;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Reflection;
using System.Text;

[assembly: AssemblyTitle("剪桥 ClipBridge")]
[assembly: AssemblyProduct("ClipBridge")]
[assembly: AssemblyVersion("0.1.1.0")]
[assembly: System.Runtime.Versioning.TargetFramework(".NETFramework,Version=v4.8")]
namespace ClipBridge {
    internal class App : Form {
        static readonly Color Ink = Color.FromArgb(20, 52, 54), Teal = Color.FromArgb(6, 107, 94),
            Muted = Color.FromArgb(70, 95, 96), Mist = Color.FromArgb(229, 243, 239);
        readonly Client client;
        readonly string id;
        readonly bool textOnly;
        readonly Label status;
        readonly Panel actions;
        bool busy;

        [DllImport("user32.dll")] static extern uint GetClipboardSequenceNumber();
        static string ReadBoard() { return Clipboard.GetText(TextDataFormat.UnicodeText); }
        static void WriteBoard(string sample) { Clipboard.SetDataObject(sample, true, 0, 0); }
        internal static DataObject TemporaryBoard(string text) {
            var data = new DataObject();
            data.SetText(text, TextDataFormat.UnicodeText);
            data.SetData("ExcludeClipboardContentFromMonitorProcessing", false, new MemoryStream(new byte[] { 1 }));
            return data;
        }
        static void WriteTemporary(string text) {
            Clipboard.SetDataObject(TemporaryBoard(text), true, 0, 0);
        }

        static Font Face(float px, bool bold = false) {
            return new Font("Microsoft YaHei UI", px, bold ? FontStyle.Bold : FontStyle.Regular, GraphicsUnit.Pixel);
        }
        static Label TextAt(Control parent, string text, int x, int y, int w, int h, int px, Color color, bool bold = false) {
            var label = new Label { Text = text, Font = Face(px,bold), ForeColor = color, TextAlign = ContentAlignment.MiddleLeft };
            label.SetBounds(x,y,w,h);
            parent.Controls.Add(label);
            return label;
        }
        static Button Btn(Control parent, string name, int x, int y, int w, int h, EventHandler click, bool primary = false) {
            var b = new Button { Text = name, Font = Face(15,true), BackColor = primary ? Teal : Mist,
                ForeColor = primary ? Color.White : Teal, FlatStyle = FlatStyle.Flat, Cursor = Cursors.Hand };
            b.FlatAppearance.BorderSize = 0;
            b.SetBounds(x,y,w,h);
            b.Click += click;
            parent.Controls.Add(b);
            return b;
        }
        internal App(Client api, string fingerprint, bool temporary = false) {
            client = api; id = fingerprint;
            textOnly = temporary;
            Text = textOnly ? "剪桥  ·  五分钟临传" : "剪桥  ·  ClipBridge";
            ClientSize = new Size(488, 456);
            BackColor = Color.White;
            Font = Face(15);
            StartPosition = FormStartPosition.CenterScreen;
            FormBorderStyle = FormBorderStyle.FixedSingle;
            MaximizeBox = false;
            TextAt(this, "剪桥", 26,18,86,46,30,Ink,true);
            TextAt(this, "WINDOWS   /   iPHONE", 112,27,216,34,14,Muted,true);
            var badge = TextAt(this, textOnly ? "临传版" : "联调版", 386,28,74,30,14,Teal,true);
            badge.BackColor = Mist; badge.TextAlign = ContentAlignment.MiddleCenter;
            actions = new Panel { Bounds = new Rectangle(0,78,488,304) };
            Controls.Add(actions);
            TextAt(actions,"首次连接",28,0,420,28,18,Ink,true);
            TextAt(actions,textOnly ? "已配对可直接使用。首次连接需登记电脑指纹并扫码。" :
                "先将电脑指纹交给管理员登记，再用 iPhone 扫码。",28,31,436,28,15,Muted);
            Btn(actions,"导出电脑指纹",28,70,209,46,Export);
            Btn(actions,"配对 iPhone",251,70,209,46,(s,e) => Run(Pair),true);
            TextAt(actions,textOnly ? "文本临传" : "剪贴板",28,143,210,30,18,Ink,true);
            if (textOnly) {
                TextAt(actions,"5 分钟有效  ·  不存历史",252,143,208,30,14,Teal,true).TextAlign = ContentAlignment.MiddleRight;
                TextAt(actions,"每次最多 1000 个字符。中转服务能读取正文。",28,175,432,26,15,Muted);
            } else TextAt(actions,"请先复制  CB-A、CB-B  或  CB-C",28,175,432,26,15,Muted);
            Btn(actions,"双向交换",28,216,textOnly ? 209 : 136,46,(s,e) => Run(() => Exchange(0,false)),true);
            Btn(actions,"只接收",textOnly ? 251 : 176,216,textOnly ? 209 : 136,46,(s,e) => Run(() => Exchange(0,true)));
            if (!textOnly) Btn(actions,"历史回取",324,216,136,46,(s,e) => Run(History));
            var revoke = Btn(actions,"撤销手机授权",324,272,136,31,(s,e) => Run(Revoke));
            revoke.BackColor = Color.White; revoke.ForeColor = Color.FromArgb(158,63,50); revoke.Font = Face(14);
            status = TextAt(this,textOnly ? "「双向交换」发送当前文本并接收新内容。\r\n「只接收」不会上传剪贴板。" :
                "就绪。联调会话须由管理员开启。",28,388,432,56,14,Muted);
            FormClosing += (s,e) => { if (busy && e.CloseReason == CloseReason.UserClosing) e.Cancel = true; };
        }
        void Export(object sender, EventArgs args) {
            using (var dlg = new SaveFileDialog { FileName = "windows.id", Filter = "电脑登记指纹 (*.id)|*.id", DefaultExt = "id" }) {
                if (dlg.ShowDialog(this) != DialogResult.OK) return;
                try {
                    if (!String.Equals(Path.GetExtension(dlg.FileName),".id",StringComparison.OrdinalIgnoreCase))
                        throw new InvalidDataException();
                    File.WriteAllText(dlg.FileName,id,Encoding.ASCII);
                    status.Text = "已导出登记指纹。只需提供这个 .id 文件。";
                } catch { status.Text = "无法保存指纹，请选择可写的 .id 文件。"; }
            }
        }
        async void Run(Func<Task<string>> op) {
            if (busy) return;
            busy = true; actions.Enabled = false; status.Text = "正在连接剪桥…";
            try { status.Text = await op(); }
            catch (Notice e) { status.Text = e.Message; }
            catch { status.Text = "未完成。请检查联调时间及网络，结果不确定时请勿重复发送。"; }
            finally { actions.Enabled = true; busy = false; }
        }
        Task<string> Exchange(long version, bool pull) {
            if (textOnly) return client.ExchangeText(pull,ReadBoard,WriteTemporary,GetClipboardSequenceNumber);
            return client.Exchange(version,pull,ReadBoard,WriteBoard,GetClipboardSequenceNumber);
        }
        static Form Dialog(string title, int width, int height) {
            return new Form { Text = title, StartPosition = FormStartPosition.CenterParent,
                FormBorderStyle = FormBorderStyle.FixedDialog, ClientSize = new Size(width,height),
                BackColor = Color.White, MaximizeBox = false, MinimizeBox = false, Font = Face(15) };
        }
        internal static Form PairWindow(Reply invite, Stopwatch elapsed) {
            var bitmap = invite.Qr();
            var form = Dialog("配对 iPhone",400,502);
            TextAt(form,"用 iPhone 相机扫码",0,12,400,42,21,Ink,true).TextAlign = ContentAlignment.MiddleCenter;
            var box = new PictureBox { Image = bitmap, SizeMode = PictureBoxSizeMode.CenterImage, Bounds = new Rectangle(20,54,360,340) };
            form.Controls.Add(box);
            TextAt(form,"确认码    " + invite.pin,0,394,400,46,25,Teal,true).TextAlign = ContentAlignment.MiddleCenter;
            var label = TextAt(form,"",0,446,400,36,15,Muted);
            label.TextAlign = ContentAlignment.MiddleCenter;
            var timer = new System.Windows.Forms.Timer { Interval = 250 };
            EventHandler refresh = (s,e) => {
                long left = invite.remainingMs - elapsed.ElapsedMilliseconds;
                if (left <= 0) { timer.Stop(); form.Close(); return; }
                label.Text = "剩余 " + ((left+999)/1000) + " 秒    ·    请勿截图或分享";
            };
            timer.Tick += refresh;
            form.Shown += refresh;
            form.Disposed += (s,e) => { timer.Dispose(); bitmap.Dispose(); };
            timer.Start();
            return form;
        }
        async Task<string> Pair() {
            var elapsed = Stopwatch.StartNew();
            var invite = await client.Post("pair/invite");
            using (var dlg = PairWindow(invite,elapsed)) dlg.ShowDialog(this);
            return "窗口已关闭。请在手机上检查授权文件，关窗不会立即撤销二维码。";
        }
        async Task<string> History() {
            var history = await client.Post("history");
            if (history.labels == null || history.labels.Length > 20) throw new InvalidDataException();
            if (history.labels.Length == 0) return "本次会话还没有历史记录。";
            using (var dlg = Dialog("历史回取",412,364)) {
                var list = new ListBox { Bounds = new Rectangle(20,20,372,264), Font = Face(16), IntegralHeight = false };
                foreach (var label in history.labels) { history.Version(label); list.Items.Add(label); }
                dlg.Controls.Add(list);
                var ok = Btn(dlg,"回取到本机",214,300,178,44,(s,e) => { dlg.DialogResult = DialogResult.OK; },true);
                ok.Enabled = false;
                list.SelectedIndexChanged += (s,e) => ok.Enabled = list.SelectedIndex >= 0;
                Btn(dlg,"取消",20,300,178,44,(s,e) => { dlg.DialogResult = DialogResult.Cancel; });
                if (dlg.ShowDialog(this) != DialogResult.OK) return "已取消回取。";
                return await client.Recall(history,(string)list.SelectedItem,ReadBoard,WriteBoard,GetClipboardSequenceNumber);
            }
        }
        async Task<string> Revoke() {
            if (MessageBox.Show(this,"手机授权和待用二维码都将失效。继续吗？","撤销授权",
                MessageBoxButtons.YesNo,MessageBoxIcon.Warning,MessageBoxDefaultButton.Button2) != DialogResult.Yes)
                return "已取消撤销。";
            if (!(await client.Post("pair/revoke")).revoked) throw new InvalidDataException();
            return "手机授权和待用二维码已撤销。";
        }
        [STAThread]
        static void Main() {
            ServicePointManager.SecurityProtocol = SecurityProtocolType.SystemDefault;
            Application.EnableVisualStyles();
            Application.SetCompatibleTextRenderingDefault(false);
            try {
                string local = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
                if (String.IsNullOrWhiteSpace(local)) throw new IOException();
                string folder = Path.Combine(local,"ClipBridge");
                Directory.CreateDirectory(folder);
                using (var lease = new FileStream(Path.Combine(folder,"session.lock"),FileMode.OpenOrCreate,FileAccess.ReadWrite,FileShare.None)) {
                    string secret = Identity.Load(folder);
                    using (var client = new Client(secret))
#if TEMPORARY_TEXT
                using (var form = new App(client, Identity.Id(secret), true)) Application.Run(form);
#else
                using (var form = new App(client, Identity.Id(secret))) Application.Run(form);
#endif
                }
            } catch { MessageBox.Show("请检查剪桥是否已打开，或本机授权目录是否可用。","剪桥"); }
        }
    }
}

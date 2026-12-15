using System;
using System.Collections.Generic;
using System.Drawing;
using System.IO;
using System.Text;
using System.Windows.Forms;
using System.Web.Script.Serialization;
using Microsoft.Web.WebView2.Core;
using Microsoft.Web.WebView2.WinForms;

class MusicWindow : Form {
    readonly WebView2 browser = new WebView2();
    readonly Label status = new Label { Dock = DockStyle.Top, Height = 28, Text = "Opening YouTube Music..." };
    readonly Button retry = new Button { Text = "Retry", Dock = DockStyle.Right, Visible = false };
    readonly string profile = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
        "Materialfy", "MusicWebView2");

    MusicWindow() {
        Text = "Materialfy - YouTube Music";
        Width = 1100;
        Height = 780;
        StartPosition = FormStartPosition.CenterScreen;
        browser.Dock = DockStyle.Fill;
        Controls.Add(browser);
        Controls.Add(status);
        status.Controls.Add(retry);
        retry.Click += delegate { browser.Reload(); };
        browser.CreationProperties = new CoreWebView2CreationProperties { UserDataFolder = profile };
        Shown += delegate { StartBrowser(); };
    }

    async void StartBrowser() {
        try {
            await browser.EnsureCoreWebView2Async(null);
            var core = browser.CoreWebView2;
            core.Settings.AreHostObjectsAllowed = false;
            core.Settings.IsWebMessageEnabled = false;
            Resize += async delegate {
                if (WindowState == FormWindowState.Minimized) {
                    browser.Visible = false;
                    try {
                        if (await core.TrySuspendAsync() && !IsDisposed && browser.Visible)
                            core.Resume();
                    } catch (InvalidOperationException) { /* Closing during suspension. */ }
                } else if (!browser.Visible) {
                    core.Resume();
                    browser.Visible = true;
                }
            };
            core.NavigationStarting += (sender, e) => {
                Uri uri;
                if (!Uri.TryCreate(e.Uri, UriKind.Absolute, out uri) || uri.Scheme != "https" ||
                    !(uri.Host == "youtube.com" || uri.Host.EndsWith(".youtube.com") ||
                      uri.Host == "google.com" || uri.Host.EndsWith(".google.com"))) {
                    e.Cancel = true;
                    return;
                }
                status.Text = "https://" + uri.Host;
                retry.Visible = false;
            };
            core.NavigationCompleted += (sender, e) => {
                if (!e.IsSuccess) {
                    status.Text = "Navigation failed: " + e.WebErrorStatus;
                    retry.Visible = true;
                } else {
                    var uri = new Uri(core.Source);
                    status.Text = "https://" + uri.Host;
                    Text = "Materialfy - " + uri.Host;
                }
            };
            core.Navigate("https://accounts.google.com/ServiceLogin?service=youtube&continue=https%3A%2F%2Fmusic.youtube.com%2F");
        } catch (Exception e) {
            status.Text = "WebView2 could not start: " + e.Message;
        }
    }

    [STAThread]
    static void Main(string[] args) {
        Application.EnableVisualStyles();
        if (args.Length >= 2 && args[0] == "--login") {
            bool completed;
            using (var window = new LoginWindow(args[1])) {
                Application.Run(window);
                completed = window.Completed;
            }
            Environment.Exit(completed ? 0 : 2);
        }
        bool first;
        using (var mutex = new System.Threading.Mutex(true, @"Local\MaterialfyMusicWebView", out first)) {
            if (!first) {
                foreach (var process in System.Diagnostics.Process.GetProcessesByName("MusicWindow")) {
                    if (process.MainWindowHandle == IntPtr.Zero) continue;
                    ShowWindow(process.MainWindowHandle, 9);
                    SetForegroundWindow(process.MainWindowHandle);
                }
                return;
            }
            using (var window = new MusicWindow()) Application.Run(window);
        }
    }
    [System.Runtime.InteropServices.DllImport("user32.dll")]
    static extern bool ShowWindow(IntPtr handle, int command);
    [System.Runtime.InteropServices.DllImport("user32.dll")]
    static extern bool SetForegroundWindow(IntPtr handle);
}

/// <summary>
/// Embedded Google sign-in for the native Windows backend. Mirrors the Linux
/// WebKit2GTK flow: the user signs in once, all YouTube Music cookies (including
/// HttpOnly SAPISID cookies) are read through WebView2's cookie manager, and the
/// payload is handed to Rust. The browser process exits immediately afterwards.
/// </summary>
class LoginWindow : Form {
    const string LoginUrl =
        "https://accounts.google.com/ServiceLogin?ltmpl=music&service=youtube&passive=true&continue=https%3A%2F%2Fwww.youtube.com%2Fsignin%3Faction_handle_signin%3Dtrue%26next%3Dhttps%253A%252F%252Fmusic.youtube.com%252F";
    const string ConfigScript = @"
(function () {
    if (location.origin !== 'https://music.youtube.com') return {};
    function get(key) {
        try {
            if (globalThis.ytcfg && globalThis.ytcfg.get) {
                var value = globalThis.ytcfg.get(key);
                if (value !== undefined && value !== null && value !== '') return value;
            }
        } catch (e) {}
        try {
            if (globalThis.yt && globalThis.yt.config_) {
                var fallback = globalThis.yt.config_[key];
                if (fallback !== undefined && fallback !== null) return fallback;
            }
        } catch (e) {}
        return '';
    }
    return {
        cookie: document.cookie || '',
        visitor_data: String(get('VISITOR_DATA') || ''),
        data_sync_id: String(get('DATASYNC_ID') || ''),
        auth_user: String(get('SESSION_INDEX') === '' ? '0' : get('SESSION_INDEX'))
    };
})()
";
    static readonly string[] CookieUrls = {
        "https://music.youtube.com",
        "https://www.youtube.com",
        "https://youtube.com",
        "https://accounts.google.com",
        "https://google.com",
        "https://www.google.com"
    };
    static readonly string[] AuthCookieNames = { "SAPISID", "__Secure-3PAPISID", "__Secure-1PAPISID" };

    // Material 3 dark colors, matching the app's sign-in page.
    static readonly Color Canvas = Color.FromArgb(20, 18, 24);
    static readonly Color SurfaceHigh = Color.FromArgb(33, 31, 38);
    static readonly Color PrimaryTone = Color.FromArgb(208, 188, 255);
    static readonly Color OnPrimaryTone = Color.FromArgb(56, 30, 114);
    static readonly Color TextMain = Color.FromArgb(230, 225, 229);
    static readonly Color TextMuted = Color.FromArgb(202, 196, 208);
    static readonly Color OutlineTone = Color.FromArgb(73, 69, 79);

    readonly WebView2 browser = new WebView2();
    readonly Panel header = new Panel { Dock = DockStyle.Top, Height = 88, BackColor = Canvas };
    readonly Label heading = new Label {
        Text = "Sign in to YouTube Music",
        Font = new Font("Segoe UI Semibold", 12f),
        ForeColor = TextMain,
        AutoSize = true,
        Location = new Point(20, 14)
    };
    readonly Label status = new Label {
        Text = "Sign in with Google. This window closes by itself once the session is captured.",
        Font = new Font("Segoe UI", 9f),
        ForeColor = TextMuted,
        AutoSize = false,
        Height = 34,
        Location = new Point(20, 46)
    };
    readonly FlowLayoutPanel bar = new FlowLayoutPanel {
        Dock = DockStyle.Bottom,
        Height = 68,
        FlowDirection = FlowDirection.RightToLeft,
        WrapContents = false,
        BackColor = SurfaceHigh,
        Padding = new Padding(16)
    };
    readonly Button done = new Button { Text = "Complete sign-in", Size = new Size(160, 36), Margin = new Padding(8, 0, 0, 0) };
    readonly Button cancel = new Button { Text = "Cancel", Size = new Size(96, 36), Margin = new Padding(0) };
    readonly Button retry = new Button { Text = "Retry", Size = new Size(84, 36), Margin = new Padding(8, 0, 0, 0), Visible = false };
    readonly Timer poll = new Timer { Interval = 1500 };
    readonly string output;
    readonly string profile = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
        "Materialfy", "LoginWebView2");
    bool capturing;
    bool completed;

    public bool Completed { get { return completed; } }

    public LoginWindow(string outputPath) {
        output = outputPath;
        Text = "Materialfy - Sign in to YouTube Music";
        Width = 900;
        Height = 860;
        MinimumSize = new Size(580, 520);
        StartPosition = FormStartPosition.CenterScreen;
        BackColor = Canvas;
        ForeColor = TextMain;
        Font = new Font("Segoe UI", 9f);
        try { Icon = Icon.ExtractAssociatedIcon(Application.ExecutablePath); } catch (Exception) { }
        browser.Dock = DockStyle.Fill;
        browser.DefaultBackgroundColor = Canvas;
        StylePrimary(done);
        StyleSecondary(cancel);
        StyleSecondary(retry);
        done.Click += delegate { BeginCapture(true); };
        cancel.Click += delegate { Close(); };
        retry.Click += delegate { retry.Visible = false; browser.Reload(); };
        status.Width = Width - 40;
        status.Anchor = AnchorStyles.Top | AnchorStyles.Left | AnchorStyles.Right;
        header.Controls.Add(heading);
        header.Controls.Add(status);
        header.SizeChanged += delegate { status.Width = Math.Max(120, header.ClientSize.Width - 40); };
        bar.Controls.Add(done);
        bar.Controls.Add(cancel);
        bar.Controls.Add(retry);
        Controls.Add(browser);
        Controls.Add(bar);
        Controls.Add(header);
        browser.CreationProperties = new CoreWebView2CreationProperties { UserDataFolder = profile };
        Shown += delegate { StartBrowser(); };
        poll.Tick += delegate { BeginCapture(false); };
        FormClosed += delegate {
            poll.Stop();
            try { browser.Dispose(); } catch (Exception) { }
        };
    }

    protected override void OnHandleCreated(EventArgs e) {
        base.OnHandleCreated(e);
        // Dark title bar and rounded corners (Windows 11); older Windows simply ignores these.
        int dark = 1;
        if (DwmSetWindowAttribute(Handle, 20, ref dark, sizeof(int)) != 0)
            DwmSetWindowAttribute(Handle, 19, ref dark, sizeof(int));
        int round = 2;
        DwmSetWindowAttribute(Handle, 33, ref round, sizeof(int));
    }

    [System.Runtime.InteropServices.DllImport("dwmapi.dll")]
    static extern int DwmSetWindowAttribute(IntPtr hwnd, int attribute, ref int value, int size);

    static void StylePrimary(Button button) {
        button.FlatStyle = FlatStyle.Flat;
        button.FlatAppearance.BorderSize = 0;
        button.BackColor = PrimaryTone;
        button.ForeColor = OnPrimaryTone;
        button.Font = new Font("Segoe UI Semibold", 9.5f);
        button.Cursor = Cursors.Hand;
    }

    static void StyleSecondary(Button button) {
        button.FlatStyle = FlatStyle.Flat;
        button.FlatAppearance.BorderSize = 1;
        button.FlatAppearance.BorderColor = OutlineTone;
        button.BackColor = SurfaceHigh;
        button.ForeColor = PrimaryTone;
        button.Font = new Font("Segoe UI", 9.5f);
        button.Cursor = Cursors.Hand;
    }

    async void StartBrowser() {
        try {
            await browser.EnsureCoreWebView2Async(null);
            var core = browser.CoreWebView2;
            core.Settings.AreHostObjectsAllowed = false;
            core.Settings.IsWebMessageEnabled = false;
            core.NewWindowRequested += delegate(object sender, CoreWebView2NewWindowRequestedEventArgs e) {
                e.Handled = true;
                if (Allowed(e.Uri)) core.Navigate(e.Uri);
            };
            core.NavigationStarting += delegate(object sender, CoreWebView2NavigationStartingEventArgs e) {
                if (!Allowed(e.Uri)) e.Cancel = true;
            };
            core.NavigationCompleted += delegate(object sender, CoreWebView2NavigationCompletedEventArgs e) {
                if (!e.IsSuccess) {
                    status.Text = "Could not load the sign-in page: " + e.WebErrorStatus;
                    return;
                }
                if (IsMusic(core.Source)) {
                    status.Text = "Capturing your YouTube Music session...";
                    BeginCapture(false);
                }
            };
            poll.Start();
            core.Navigate(LoginUrl);
        } catch (Exception e) {
            status.Text = "WebView2 could not start: " + e.Message;
        }
    }

    static bool Allowed(string raw) {
        Uri uri;
        if (!Uri.TryCreate(raw, UriKind.Absolute, out uri) || uri.Scheme != "https") return false;
        return uri.Host == "youtube.com" || uri.Host.EndsWith(".youtube.com") ||
               uri.Host == "google.com" || uri.Host.EndsWith(".google.com") ||
               uri.Host == "gstatic.com" || uri.Host.EndsWith(".gstatic.com") ||
               uri.Host == "googleusercontent.com" || uri.Host.EndsWith(".googleusercontent.com");
    }

    static bool IsMusic(string raw) {
        Uri uri;
        return Uri.TryCreate(raw, UriKind.Absolute, out uri) &&
               uri.Scheme == "https" && uri.Host == "music.youtube.com";
    }

    async void BeginCapture(bool manual) {
        if (capturing || completed) return;
        var core = browser.CoreWebView2;
        if (core == null) return;
        if (!IsMusic(core.Source)) {
            if (manual) status.Text = "Finish signing in until YouTube Music opens, then click Complete sign-in.";
            return;
        }
        capturing = true;
        status.Text = "Capturing your YouTube Music session...";
        try {
            var cookies = new Dictionary<string, string>(StringComparer.Ordinal);
            foreach (var url in CookieUrls) {
                var list = await core.CookieManager.GetCookiesAsync(url);
                foreach (var cookie in list) {
                    if (string.IsNullOrEmpty(cookie.Name) || cookies.ContainsKey(cookie.Name)) continue;
                    cookies[cookie.Name] = cookie.Value == null ? "" : cookie.Value;
                }
            }
            var config = new Dictionary<string, object>();
            try {
                string configJson = await core.ExecuteScriptAsync(ConfigScript);
                var parsed = new JavaScriptSerializer().DeserializeObject(configJson) as Dictionary<string, object>;
                if (parsed != null) config = parsed;
            } catch (Exception) { }
            object documentCookie;
            if (config.TryGetValue("cookie", out documentCookie) && documentCookie is string) {
                foreach (var part in ((string)documentCookie).Split(';')) {
                    string piece = part.Trim();
                    int eq = piece.IndexOf('=');
                    if (eq <= 0) continue;
                    string name = piece.Substring(0, eq).Trim();
                    if (!cookies.ContainsKey(name)) cookies[name] = piece.Substring(eq + 1).Trim();
                }
            }
            bool hasAuth = false;
            foreach (var name in AuthCookieNames) {
                string value;
                if (cookies.TryGetValue(name, out value) && !string.IsNullOrEmpty(value)) {
                    hasAuth = true;
                    break;
                }
            }
            if (!hasAuth) {
                capturing = false;
                status.Text = manual
                    ? "Not signed in yet - complete Google sign-in first."
                    : "Waiting for Google sign-in...";
                return;
            }
            var header = new StringBuilder();
            foreach (var pair in cookies) {
                if (header.Length > 0) header.Append("; ");
                header.Append(pair.Key).Append('=').Append(pair.Value);
            }
            var payload = new Dictionary<string, object>();
            payload["cookie"] = header.ToString();
            payload["visitor_data"] = Field(config, "visitor_data");
            payload["data_sync_id"] = Field(config, "data_sync_id");
            payload["auth_user"] = Field(config, "auth_user");
            string json = new JavaScriptSerializer().Serialize(payload);
            string temp = output + ".tmp";
            File.WriteAllText(temp, "MATERIALFY_AUTH_JSON:" + json + Environment.NewLine, new UTF8Encoding(false));
            if (File.Exists(output)) File.Delete(output);
            File.Move(temp, output);
            completed = true;
            status.Text = "Session captured. Closing...";
            poll.Stop();
            Close();
        } catch (Exception e) {
            capturing = false;
            status.Text = "Could not capture the session: " + e.Message;
        }
    }

    static string Field(Dictionary<string, object> config, string name) {
        object value;
        if (!config.TryGetValue(name, out value) || value == null) return "";
        return Convert.ToString(value);
    }
}

using System;
using System.IO;
using System.Windows.Forms;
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
    static void Main() {
        Application.EnableVisualStyles();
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

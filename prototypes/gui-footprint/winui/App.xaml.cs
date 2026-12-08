// PROTOTYPE for #22 (GUI stack decision): throwaway. A tray icon plus one window that polls the
// service's Status every second, so the footprint spike measures a realistic resident client.
//
//   SolSpikeWinUI.exe --pipe sol-gui-spike [--close-after 20] [--log ready.log]
using System.IO.Pipes;
using System.Text;
using System.Text.Json;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;

namespace SolSpikeWinUI;

public partial class App : Application
{
    MainWindow? window;
    Tray? tray;
    DispatcherQueue? ui;
    DispatcherQueueTimer? closeTimer;
    string? logPath;
    readonly object gate = new();
    (string, string) latest = ("Waiting for the service…", "");

    public (string, string) Latest { get { lock (gate) return latest; } }

    public App()
    {
        InitializeComponent();
        // Closing the last window must not end the process: the tray keeps it alive until Quit.
        DispatcherShutdownMode = DispatcherShutdownMode.OnExplicitShutdown;
    }

    static string? Arg(string[] args, string name)
    {
        int i = Array.IndexOf(args, name);
        return i >= 0 && i + 1 < args.Length ? args[i + 1] : null;
    }

    protected override void OnLaunched(LaunchActivatedEventArgs launch)
    {
        var args = Environment.GetCommandLineArgs();
        // NamedPipeClientStream wants the bare name, without \\.\pipe\.
        var pipe = (Arg(args, "--pipe") ?? "sol-gui-spike").Replace(@"\\.\pipe\", "");
        logPath = Arg(args, "--log");
        ui = DispatcherQueue.GetForCurrentThread();

        tray = new Tray(Path.Combine(AppContext.BaseDirectory, "sol-icon.ico"), OpenWindow, Quit);
        _ = Task.Run(() => Poll(pipe));
        OpenWindow();

        if (int.TryParse(Arg(args, "--close-after"), out var secs))
        {
            closeTimer = ui.CreateTimer();
            closeTimer.Interval = TimeSpan.FromSeconds(secs);
            closeTimer.IsRepeating = false;
            closeTimer.Tick += (_, _) => window?.Close();
            closeTimer.Start();
        }
    }

    void OpenWindow()
    {
        if (window != null) { window.Activate(); return; }
        window = new MainWindow(this);
        window.Closed += (_, _) =>
        {
            window = null;
            // Give WinUI its best shot at shrinking once the UI is gone, as a real app would.
            ui?.TryEnqueue(DispatcherQueuePriority.Low, () =>
            {
                GC.Collect();
                GC.WaitForPendingFinalizers();
                GC.Collect();
            });
        };
        window.Activate();
    }

    void Quit()
    {
        tray?.Dispose();
        Exit();
    }

    public void LogReady()
    {
        if (logPath is null) return;
        File.AppendAllText(logPath, $"ready {DateTimeOffset.UtcNow.ToUnixTimeMilliseconds()}\n");
    }

    void Set(string summary, string json)
    {
        lock (gate) latest = (summary, json);
        ui?.TryEnqueue(() => tray?.SetTip(summary));
    }

    async Task Poll(string pipe)
    {
        long polls = 0;
        var pretty = new JsonSerializerOptions { WriteIndented = true };
        while (true)
        {
            try
            {
                using var stream = new NamedPipeClientStream(".", pipe, PipeDirection.InOut, PipeOptions.Asynchronous);
                await stream.ConnectAsync(2000);
                using var reader = new StreamReader(stream, new UTF8Encoding(false));
                using var writer = new StreamWriter(stream, new UTF8Encoding(false)) { AutoFlush = true, NewLine = "\n" };
                await writer.WriteLineAsync("{\"type\":\"hello\",\"protocol\":2}");
                var hello = await reader.ReadLineAsync();
                if (hello is null || !hello.Contains("\"hello\"")) throw new IOException($"bad handshake: {hello}");
                while (true)
                {
                    await writer.WriteLineAsync("{\"type\":\"status\"}");
                    var line = await reader.ReadLineAsync() ?? throw new IOException("service closed the pipe");
                    polls++;
                    using var doc = JsonDocument.Parse(line);
                    int devices = doc.RootElement.TryGetProperty("devices", out var d) ? d.GetArrayLength() : 0;
                    Set($"SoL spike: {devices} GPU(s), poll {polls}", JsonSerializer.Serialize(doc.RootElement, pretty));
                    await Task.Delay(1000);
                }
            }
            catch (Exception e)
            {
                Set($"SoL spike: lost or can't reach {pipe} ({e.Message})", "");
            }
            await Task.Delay(1000);
        }
    }
}

// Throwaway #224. Windows x64. The guest and explicitly authorized host service trials use the SCM.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.IO.Pipes;
using System.Linq;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Security.Principal;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using Microsoft.Win32.SafeHandles;

static partial class Trial
{
    const string Pin = "809C339627136CB618B1C702A330045614D90BED42A9A4C74F0D817D8142845A";
    const string Name = "SpeedOfLight.Prototype224";
    static readonly string ConsolePath = Path.Combine(AppContext.BaseDirectory, "PresentMon-2.6.1-x64.exe");
    static volatile bool cancel;
    [DllImport("kernel32.dll")]
    static extern uint SetThreadExecutionState(uint state);

    [DllImport("advapi32.dll", SetLastError = true)]
    static extern bool OpenProcessToken(SafeProcessHandle process, uint access, out SafeAccessTokenHandle token);
    [DllImport("kernel32.dll")]
    static extern bool GetNamedPipeClientProcessId(SafePipeHandle pipe, out int id);
    [DllImport("kernel32.dll")]
    static extern bool GetNamedPipeServerProcessId(SafePipeHandle pipe, out int id);
    [DllImport("advapi32.dll", CharSet = CharSet.Unicode)]
    static extern uint ControlTraceW(ulong handle, string name, [In, Out] byte[] properties, uint code);

    // Query by default. The flush experiment uses a fresh, private name. Never stop by name.
    static (uint error, uint events, uint buffers) Query(string name, bool flush = false)
    {
        // x64 EVENT_TRACE_PROPERTIES with trailing UTF-16 session and log names.
        var b = new byte[4224];
        BitConverter.GetBytes(b.Length).CopyTo(b, 0);
        BitConverter.GetBytes(2168).CopyTo(b, 112);
        BitConverter.GetBytes(120).CopyTo(b, 116);
        var error = ControlTraceW(0, name, b, flush ? 3u : 0u);
        return (error, BitConverter.ToUInt32(b, 88), BitConverter.ToUInt32(b, 100));
    }

    static void Require(bool valid, string reason)
    {
        if (!valid) throw new InvalidOperationException(reason);
    }

    static long Birth(Process p) => p.StartTime.ToUniversalTime().ToFileTimeUtc();

    static void Verify(Process p, long birth, string role, bool requireTrace = false)
    {
        // Pin the original process object while checking its token and lifetime.
        Require(p.Id > 0 && !p.SafeHandle.IsInvalid && !p.HasExited && Birth(p) == birth, "Exited or reused PID");
        // WindowsIdentity duplicates the token to inspect enabled (rather than deny-only) groups.
        Require(OpenProcessToken(p.SafeHandle, 0x0008 | 0x0002, out var token), "Cannot verify process token");
        using (token)
        using (var who = new WindowsIdentity(token.DangerousGetHandle()))
        using (var self = WindowsIdentity.GetCurrent())
        {
            Require(who.User != null && self.User != null && who.User.Equals(self.User) && p.SessionId == Process.GetCurrentProcess().SessionId,
                "Account or session mismatch");
            var principal = new WindowsPrincipal(who);
            bool admin = principal.IsInRole(WindowsBuiltInRole.Administrator);
            bool plu = principal.IsInRole(new SecurityIdentifier("S-1-5-32-559"));
            Console.Error.WriteLine($"{role} pid={p.Id} same-user=yes session={p.SessionId} admin={admin} PerformanceLogUsers={plu}");
            Require(!admin && !who.IsSystem && (!requireTrace || plu), "Need an unelevated account with existing trace rights");
        }
    }

    static Process Start(string file, bool stream, params string[] args)
    {
        var info = new ProcessStartInfo(file) { UseShellExecute = false, RedirectStandardOutput = stream,
            RedirectStandardError = stream && !args.Contains(Name + ".Other") };
        foreach (var arg in args) info.ArgumentList.Add(arg);
        return Process.Start(info) ?? throw new InvalidOperationException("Cannot start trial process");
    }

    // Two small, non-activating windows with different update cadences. No input or external assets.
    static void Scene(Func<Task>? client = null)
    {
        // Request an active display once for the visible workload. No persistent power changes.
        Require(SetThreadExecutionState(2) != 0, "Cannot request an active display");
        var app = new Application();
        var labels = new TextBlock[2];
        for (int i = 0; i < 2; i++)
        {
            labels[i] = new TextBlock { Margin = new Thickness(12), FontSize = 18 };
            new Window { Title = $"SOL frame trial {i+1}", Content = labels[i], Width = 240, Height = 108,
                Left = 40 + 260*i, Top = 64, Topmost = true, ShowActivated = false, ShowInTaskbar = false }.Show();
        }
        var clock = Stopwatch.StartNew();
        if (client != null)
            app.Startup += async (_,_) => {
                try { await client(); }
                catch (Exception e) { Console.Error.WriteLine(e); Environment.ExitCode = 1; }
                finally { app.Shutdown(); }
            };
        int n = 0;
        CompositionTarget.Rendering += (_,_) => {
            labels[0].Text = $"Main surface   {++n}";
            if (n % 4 == 0) labels[1].Text = $"Second surface   {n/4}";
        };
        var timer = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromMilliseconds(100) };
        timer.Tick += (_,_) => { if (clock.Elapsed.TotalSeconds > (client == null ? 23 : 30)) app.Shutdown(); };
        timer.Start();
        app.Run();
    }

    static string[] CaptureArgs(int pid, string name, int seconds, bool counters = false, bool presentsOnly = false, bool frameType = true)
    {
        Require(pid > 0, "Missing target");
        Require(Query(name).error == 4201, "Trace occupied or cannot establish absence. No takeover.");
        return ["--process_id", pid.ToString(), "--session_name", name,
            "--output_stdout", "--no_console_stats", "--no_track_input", "--no_track_gpu",
            ..(presentsOnly ? new[]{"--no_track_display"} : frameType ? new[]{"--track_frame_type"} : Array.Empty<string>()),
            "--qpc_time_ms", "--v2_metrics", "--set_circular_buffer_size", "8192",
            "--timed", seconds.ToString(), "--terminate_after_timed",
            ..(counters ? new[] {"--track_etw_status"} : Array.Empty<string>())];
    }

    static Process Collect(int pid, string name, int seconds, bool counters = false, bool presentsOnly = false, bool frameType = true)
        => Start(ConsolePath, true, CaptureArgs(pid,name,seconds,counters,presentsOnly,frameType));

    static async Task Run(StreamWriter output, Process target, Process client, string mode)
    {
        using var verified = File.Open(ConsolePath, FileMode.Open, FileAccess.Read, FileShare.Read);
        Require(Convert.ToHexString(SHA256.HashData(verified)) == Pin, "Collector digest mismatch");
        Require(!client.HasExited && !target.HasExited, "Target or client exited");
        int ticks = 0;
        using var control = new Timer(_ => Interlocked.Increment(ref ticks), null, 0, 250);
        bool pulse = mode is "flush" or "early" or "fast";
        int period = mode == "fast" ? 50 : 100;
        string ownName = pulse ? Name + "." + Guid.NewGuid().ToString("N") : Name;
        using var pm = Collect(target.Id, ownName, 5, mode == "counters");
        var diagnostic = pm.StandardError.ReadToEndAsync();
        bool interrupted = false;
        var chains = new Dictionary<string,List<double>>();
        int rows = 0, dropped = 0, unknown = 0, polls = 0;
        uint lost = 0, buffers = 0;
        var elapsed = Stopwatch.StartNew();
        int next = 0;
        bool sent = false, cancelled = false;
        var ages = new List<double>();
        var warm = new List<double>();
        int flushes = 0;
        int notices = 0;
        bool IsStatus(string? row)
        {
            if (row == null || !row.StartsWith("[ETW Status]")) return false;
            if (++notices == 1) Console.Error.WriteLine(row);
            foreach (string field in new[]{"EventsLost", "BuffersLost", "OverflowedPresents"})
            {
                var hit = System.Text.RegularExpressions.Regex.Match(row, field + @"=(\d+)");
                if (!hit.Success || hit.Groups[1].Value != "0") interrupted = true;
            }
            return true;
        }
        Task<string?>? lineTask = null;
        try
        {
            Verify(pm, Birth(pm), "collector", true);
            if (mode is "early" or "fast")
            {
                // Waiting for a header before the first flush makes startup a full buffer late.
                lineTask = pm.StandardOutput.ReadLineAsync();
                while (!lineTask.IsCompleted && elapsed.ElapsedMilliseconds < 4000)
                {
                    Require(!cancel && !client.HasExited && !target.HasExited && !pm.HasExited, "Capture ended at startup");
                    var check = Query(ownName);
                    Require(check.error == 4201 || check.error == 0 && check.events == 0 && check.buffers == 0,
                        "Cannot verify new trace");
                    if (check.error == 0)
                    {
                        Require(Query(ownName, flush: true).error == 0, "Initial flush failed");
                        flushes++;
                    }
                    await Task.WhenAny(lineTask, Task.Delay(period));
                }
            }
            string? header;
            do
            {
                lineTask ??= pm.StandardOutput.ReadLineAsync();
                header = await lineTask.WaitAsync(TimeSpan.FromSeconds(4));
                lineTask = null;
            }
            while (IsStatus(header) && !interrupted && elapsed.ElapsedMilliseconds < 4500);
            Require(header != null, "No header from collector");
            Console.Error.WriteLine(header);
            var cols = header!.Split(',');
            int pid = Array.IndexOf(cols, "ProcessID"), swap = Array.IndexOf(cols, "SwapChainAddress"),
                display = Array.IndexOf(cols, "DisplayedTime");
            Require(Math.Min(pid,Math.Min(swap,display)) >= 0, "Unsupported collector header");
            int cpu = Array.IndexOf(cols, "CPUStartQPCTime"), latency = Array.IndexOf(cols, "DisplayLatency");
            lineTask = pm.StandardOutput.ReadLineAsync();
            while (elapsed.ElapsedMilliseconds < 8500)
            {
                if (cancel || client.HasExited || target.HasExited || mode == "cancel" && rows >= 20)
                {
                    cancelled = true;
                    Console.Error.WriteLine("Subscription ended. Draining bounded trace.");
                    break;
                }
                if (mode == "failure" && rows >= 20)
                    throw new InvalidDataException("Injected reader fault");
                if (elapsed.ElapsedMilliseconds >= next)
                {
                    next = (int)elapsed.ElapsedMilliseconds + (pulse ? period : 250);
                    var q = Query(ownName);
                    if (q.error == 0)
                    {
                        polls++;
                        lost = q.events;
                        buffers = q.buffers;
                        if (pulse && !pm.HasExited && lost == 0 && buffers == 0)
                        {
                            var result = Query(ownName, flush: true);
                            if (result.error == 0) flushes++;
                            else if (result.error != 4201) throw new IOException($"Flush failed ({result.error})");
                        }
                    }
                    if (q.error == 4201 && polls > 0 && elapsed.ElapsedMilliseconds >= 4900) break;
                    if (q.error != 0 || lost != 0 || buffers != 0) interrupted = true;
                    if (interrupted) break;
                }
                if (!lineTask.IsCompleted) await Task.WhenAny(lineTask, Task.Delay(50));
                if (!lineTask.IsCompleted) continue;
                string? line = await lineTask;
                if (line == null) break;
                lineTask = pm.StandardOutput.ReadLineAsync();
                if (IsStatus(line)) { if (interrupted) break; continue; }
                var row = line.Split(',');
                Require(row.Length == cols.Length && row[pid] == target.Id.ToString(), "Unexpected row or target");
                rows++;
                if (row[display] == "NA") { dropped++; continue; }
                Require(double.TryParse(row[display], NumberStyles.Float, CultureInfo.InvariantCulture, out var ms)
                    && double.IsFinite(ms) && ms >= 0, "Invalid display duration");
                if (ms == 0) { unknown++; continue; }
                if (cpu >= 0 && latency >= 0 && double.TryParse(row[cpu], out var start) &&
                    double.TryParse(row[latency], out var delay) && start > 0)
                {
                    var age = Stopwatch.GetTimestamp() * 1000.0 / Stopwatch.Frequency - start - delay - ms;
                    ages.Add(age);
                    if (elapsed.ElapsedMilliseconds >= 2500) warm.Add(age);
                }
                if (!chains.TryGetValue(row[swap], out var values)) chains.Add(row[swap], values = new());
                values.Add(ms);
                if (values.Count <= 3 || values.Count % 240 == 0)
                {
                    Require(!target.HasExited && !client.HasExited, "Target or client exited");
                    await output.WriteLineAsync($"t={elapsed.ElapsedMilliseconds}ms surface={chains.Keys.ToList().IndexOf(row[swap])+1} sample={values.Count} displayed={ms:F3}ms");
                    sent = true;
                }
            }
        }
        finally
        {
            // On reader failure, drain stdout so PresentMon can honour its own timer and stop ETW.
            try
            {
                if (lineTask != null) await lineTask.WaitAsync(TimeSpan.FromSeconds(6));
                await pm.StandardOutput.ReadToEndAsync().WaitAsync(TimeSpan.FromSeconds(7));
            }
            catch (Exception ex) { Console.Error.WriteLine(ex.Message); }
            if (!pm.WaitForExit(3000)) Console.Error.WriteLine("Collector exceeded its time limit. Check trace state.");
            var after = Query(ownName);
            var warnings = await diagnostic.WaitAsync(TimeSpan.FromSeconds(2));
            Console.Error.Write(warnings);
            if (warnings.Contains("overflow", StringComparison.OrdinalIgnoreCase) ||
                warnings.Contains("lost", StringComparison.OrdinalIgnoreCase)) interrupted = true;
            Console.Error.WriteLine($"rows={rows} undisplayed={dropped} zero-duration={unknown} surfaces={chains.Count} ETW queries={polls} notices={notices} eventsLost={lost} buffersLost={buffers} interrupted={interrupted} mockTicks={ticks} traceAfter={after.error}");
            foreach (var pair in chains.Values)
                Console.Error.WriteLine($"surface samples={pair.Count} mean={pair.Average():F3}ms");
            Console.Error.WriteLine($"Explicit flushes={flushes}");
            foreach (var group in new[] {ages, warm}.Where(list => list.Count > 0))
            {
                group.Sort();
                string span = group == ages ? "all" : "after 2.5 s";
                Console.Error.WriteLine($"Approximate end-to-reader age (ms, {span}) n={group.Count} min={group[0]:F1} median={group[group.Count/2]:F1} p95={group[(group.Count-1)*95/100]:F1} max={group[^1]:F1}");
            }
            Require(pm.HasExited && pm.ExitCode == 0 && after.error == 4201, "Collector or cleanup failed");
        }
        if (!cancelled) Require(!interrupted && sent && polls > 0, "Insufficient reliable stream evidence");
    }

    static async Task Broker(string pipeName, string mode)
    {
        using var pipe = new NamedPipeServerStream(pipeName, PipeDirection.InOut, 1,
            PipeTransmissionMode.Byte, PipeOptions.Asynchronous | PipeOptions.CurrentUserOnly);
        await pipe.WaitForConnectionAsync().WaitAsync(TimeSpan.FromSeconds(5));
        Require(GetNamedPipeClientProcessId(pipe.SafePipeHandle, out int clientId), "Unknown client");
        using var client = Process.GetProcessById(clientId);
        Verify(client, Birth(client), "client");
        using var reader = new BinaryReader(pipe, System.Text.Encoding.UTF8, true);
        int id = reader.ReadInt32();
        long birth = reader.ReadInt64();
        Require(id > 0, "Invalid PID");
        using var target = Process.GetProcessById(id);
        Verify(target, birth, "target");
        using var output = new StreamWriter(pipe) { AutoFlush = true };
        await Run(output, target, client, mode);
    }

    static async Task<int> Client(string mode, int id, long birth)
    {
        string pipeName = "SOL224-" + Guid.NewGuid().ToString("N");
        using var service = Start(Environment.ProcessPath!, false, "broker", pipeName, mode);
        using var pipe = new NamedPipeClientStream(".", pipeName, PipeDirection.InOut,
            PipeOptions.Asynchronous, TokenImpersonationLevel.Identification);
        await pipe.ConnectAsync(5000);
        Require(GetNamedPipeServerProcessId(pipe.SafePipeHandle, out int server) && server == service.Id &&
            !service.HasExited, "Unexpected broker");
        using (var request = new BinaryWriter(pipe, System.Text.Encoding.UTF8, true))
        {
            request.Write(id);
            request.Write(birth);
        }
        using var reader = new StreamReader(pipe);
        while (await reader.ReadLineAsync() is string line) Console.WriteLine(line);
        await service.WaitForExitAsync().WaitAsync(TimeSpan.FromSeconds(12));
        return service.ExitCode;
    }

    [STAThread]
    static int Main(string[] args)
    {
        CultureInfo.DefaultThreadCurrentCulture = CultureInfo.InvariantCulture;
        Console.CancelKeyPress += (_, e) => { e.Cancel = true; cancel = true; };
        try
        {
            var mode = args.FirstOrDefault() ?? "demo";
            if (mode == "survivor") { SurviveCaller().GetAwaiter().GetResult(); return 0; }
            if (mode == "simulated-caller") return SimulatedCaller();
            if (mode == "simulated-owner") return SimulatedOwner();
            if (mode == "coordinate") { Coordinate().GetAwaiter().GetResult(); return 0; }
            if (mode == "reconcile") { ReconcileTimeouts().GetAwaiter().GetResult(); return 0; }
            if (mode.StartsWith("display-")) return Display(args);
            if (mode.StartsWith("guest-")) return Guest(args);
            if (mode == "scene") { Scene(); return 0; }
            if (mode == "off") { Console.WriteLine($"Disabled. Trace query={Query(Name).error} (4201 = absent)"); return 0; }
            using var self = Process.GetCurrentProcess();
            Verify(self, Birth(self), mode, true);
            if (mode == "broker") { Broker(args[1], args[2]).GetAwaiter().GetResult(); return 0; }
            if (mode == "zero") return Client(mode, 0, 0).GetAwaiter().GetResult();
            if (mode == "stale") return Client(mode, self.Id, Birth(self)-1).GetAwaiter().GetResult();
            if (mode == "--pid")
            {
                using var p = Process.GetProcessById(int.Parse(args[1]));
                Verify(p, Birth(p), "chosen");
                return Client(mode, p.Id, Birth(p)).GetAwaiter().GetResult();
            }
            Require(mode is "demo" or "compete" or "cancel" or "failure" or "exited" or "counters" or "flush" or "early" or "fast", "Unknown mode");
            using var scene = Start(Environment.ProcessPath!, false, "scene");
            try
            {
                long birth = Birth(scene);
                if (mode == "exited") { scene.Kill(); scene.WaitForExit(); }
                else Thread.Sleep(3000);
                if (mode != "compete") return Client(mode, scene.Id, birth).GetAwaiter().GetResult();
                using var pinned = File.Open(ConsolePath, FileMode.Open, FileAccess.Read, FileShare.Read);
                Require(Convert.ToHexString(SHA256.HashData(pinned)) == Pin, "Collector digest mismatch");
                string other = Name + ".Other";
                using var peer = Collect(scene.Id, other, 10);
                var drain = peer.StandardOutput.BaseStream.CopyToAsync(Stream.Null);
                try
                {
                    Thread.Sleep(1000);
                    Require(Query(other).error == 0 && !peer.HasExited, "Peer did not start");
                    int code = Client(mode, scene.Id, birth).GetAwaiter().GetResult();
                    Require(Query(other).error == 0 && !peer.HasExited, "Peer ended early");
                    Console.WriteLine("Peer still active after capture. Waiting for its own timer.");
                    return code;
                }
                finally
                {
                    drain.Wait(TimeSpan.FromSeconds(12));
                    Require(peer.WaitForExit(2000) && peer.ExitCode == 0 && Query(other).error == 4201, "Check peer cleanup");
                    Console.WriteLine("Peer stopped independently.");
                }
            }
            finally { if (!scene.HasExited) { scene.CloseMainWindow(); if (!scene.WaitForExit(500)) scene.Kill(); } }
        }
        catch (Exception ex) { Console.Error.WriteLine($"{ex.TargetSite?.Name} / {ex.Message}"); return 1; }
    }
}

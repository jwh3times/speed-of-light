// Throwaway #224. LocalService fixture for the guest and authorized desktop trials.
using System;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.IO.Pipes;
using System.Linq;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Security.Principal;
using System.ServiceProcess;
using System.Text;
using System.Threading.Tasks;
using Microsoft.Win32.SafeHandles;

static partial class Trial
{
    const string GuestService = "Sol224Trial";
    const string GuestDir = @"C:\Sol224Trial\";
    [DllImport("advapi32.dll", SetLastError=true)]
    static extern bool GetTokenInformation(SafeAccessTokenHandle token, int kind, byte[] data, int size, out int used);
    [DllImport("advapi32.dll", CharSet=CharSet.Unicode)]
    static extern bool LookupPrivilegeNameW(string? system, ref long luid, StringBuilder name, ref int count);
    [DllImport("advapi32.dll", CharSet=CharSet.Unicode)]
    static extern uint StartTraceW(out ulong session, string name, [In,Out] byte[] data);
    [DllImport("kernel32.dll")]
    static extern bool GetNamedPipeClientSessionId(SafePipeHandle pipe, out int session);

    static void Rights(Process p, bool service, string role, bool traceGroup = false)
    {
        WindowsIdentity Identity()
        {
            if (p.Id == Environment.ProcessId) return WindowsIdentity.GetCurrent();
            Require(OpenProcessToken(p.SafeHandle, 10, out var child), "Cannot open collector token");
            using (child) return new WindowsIdentity(child.DangerousGetHandle());
        }
        using (var id = Identity())
        {
            var principal = new WindowsPrincipal(id);
            bool admin = principal.IsInRole(WindowsBuiltInRole.Administrator);
            bool plu = principal.IsInRole(new SecurityIdentifier("S-1-5-32-559"));
            bool local = id.User?.Value == "S-1-5-19";
            Console.WriteLine($"{role} LocalService={local} admin={admin} PerformanceLogUsers={plu} session={p.SessionId}");
            Require(!id.IsSystem && !admin && plu == traceGroup && local == service, "Unexpected trial identity");
            var data = new byte[4096];
            Require(GetTokenInformation(id.AccessToken, 3, data, data.Length, out _), "Cannot inspect privileges");
            for (int i = 0; i < BitConverter.ToInt32(data); i++)
            {
                long luid = BitConverter.ToInt64(data, 4 + 12*i);
                int count = 128;
                var name = new StringBuilder(count);
                Require(LookupPrivilegeNameW(null, ref luid, name, ref count), "Unknown privilege");
                Console.WriteLine($"{role} privilege={name} enabled={(BitConverter.ToInt32(data,12+12*i)&2)!=0}");
                Require(name.ToString() == "SeChangeNotifyPrivilege", "Unexpected trial privilege");
            }
        }
    }

    // Negative control. A new real-time session, no providers, and no stop by name.
    static void Denied()
    {
        var b = new byte[4224];
        BitConverter.GetBytes(b.Length).CopyTo(b, 0);
        BitConverter.GetBytes(1u).CopyTo(b, 40); // QPC
        BitConverter.GetBytes(0x20000u).CopyTo(b, 44); // WNODE_FLAG_TRACED_GUID
        BitConverter.GetBytes(0x100u).CopyTo(b, 64); // EVENT_TRACE_REAL_TIME_MODE
        BitConverter.GetBytes(120).CopyTo(b, 116);
        uint error = StartTraceW(out var handle, Name + ".Denied." + Guid.NewGuid().ToString("N"), b);
        Console.WriteLine($"Client StartTrace={error} (expect 5)");
        if (error == 0) ControlTraceW(handle, null!, b, 1);
        Require(error == 5, "No evidence of access denial");
    }

    // Launch a filtered copy of the job user. No account changes, no added rights.
    [StructLayout(LayoutKind.Sequential)]
    struct Group { public IntPtr sid; public uint attrs; }
    [StructLayout(LayoutKind.Sequential)]
    struct Created { public IntPtr process, thread; public int pid, tid; }
    [DllImport("advapi32.dll", SetLastError=true)]
    static extern bool CreateRestrictedToken(SafeAccessTokenHandle original, uint flags, int count, Group[] deny,
        int n, IntPtr privileges, int r, IntPtr restrict, out SafeAccessTokenHandle token);
    [DllImport("advapi32.dll", CharSet=CharSet.Unicode, SetLastError=true)]
    static extern bool CreateProcessAsUserW(SafeAccessTokenHandle user, string file, StringBuilder command, IntPtr sa,
        IntPtr ta, bool inherit, uint flags, IntPtr env, string dir, byte[] startup, out Created result);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
    [DllImport("kernel32.dll")] static extern bool GetExitCodeProcess(IntPtr h, out int exit);

    static int Filtered(string pipe, string mode = "guest-client", bool retainTrace = false)
    {
        if (mode == "guest-client")
            Require(Environment.GetEnvironmentVariable("GITHUB_ACTIONS") == "true", "Disposable guest required");
        using var self = Process.GetCurrentProcess();
        // The filtered handle inherits its access mask. Its launcher needs ASSIGN_PRIMARY too.
        Require(OpenProcessToken(self.SafeHandle, 0x1 | 0x2 | 0x8, out var original), "Cannot read job token");
        using var source = original;
        var groups = new Group[2];
        try
        {
            for (int i = 0; i < 2; i++)
            {
                var sid = new SecurityIdentifier(i == 0 ? "S-1-5-32-544" : "S-1-5-32-559");
                var bytes = new byte[sid.BinaryLength];
                sid.GetBinaryForm(bytes, 0);
                groups[i].sid = Marshal.AllocHGlobal(bytes.Length);
                Marshal.Copy(bytes, 0, groups[i].sid, bytes.Length);
            }
            if (!CreateRestrictedToken(source, 1, retainTrace ? 1 : 2, groups, 0, IntPtr.Zero, 0, IntPtr.Zero, out var filtered))
                throw new Win32Exception();
            using var reduced = filtered;
            string file = Environment.ProcessPath!;
            var startup = new byte[104]; // x64 STARTUPINFOW
            startup[0] = 104;
            if (!CreateProcessAsUserW(reduced, file, new StringBuilder($"\"{file}\" {mode} {pipe}"),
                IntPtr.Zero, IntPtr.Zero, false, 0, IntPtr.Zero, AppContext.BaseDirectory, startup, out var child))
                throw new Win32Exception();
            try
            {
                using var process = Process.GetProcessById(child.pid);
                Require(process.WaitForExit(35000), "Client timed out");
                Require(GetExitCodeProcess(child.process, out int code), "Cannot read client exit");
                return code;
            }
            finally { CloseHandle(child.thread); CloseHandle(child.process); }
        }
        finally { foreach (var g in groups) Marshal.FreeHGlobal(g.sid); }
    }

    [DllImport(@"C:\Sol224Trial\Warp.dll")]
    static extern int RenderTrial(out int presented, out int occluded);

    static async Task GuestClient(string name, string fault)
    {
        using var self = Process.GetCurrentProcess();
        Rights(self, false, "client");
        Denied();
        using var pipe = new NamedPipeClientStream(".", name, PipeDirection.InOut,
            PipeOptions.Asynchronous, TokenImpersonationLevel.Identification);
        await pipe.ConnectAsync(8000);
        using var reader = new StreamReader(pipe);
        // No buffered writer to flush after the service has disconnected.
        static ValueTask SelectPid(NamedPipeClientStream channel, int pid) =>
            channel.WriteAsync(Encoding.UTF8.GetBytes($"{pid}\n"));
        await SelectPid(pipe,0);
        Require(await reader.ReadLineAsync() == "refused", "PID zero accepted");
        await SelectPid(pipe,self.Id+1);
        Require(await reader.ReadLineAsync() == "refused", "Foreign PID accepted");
        var render = Task.Run(() => {
            int result = RenderTrial(out int good, out int hidden);
            Console.WriteLine($"WARP result=0x{result:X8} successfulPresents={good} occluded={hidden}");
            Require(result >= 0 && good > 0, "No WARP workload");
        });
        await SelectPid(pipe,self.Id);
        if (fault == "crash")
        {
            Require(await NextLine(reader,10) == "collector unavailable", "No collector failure notification");
            Require(await reader.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(16)) == null, "Unexpected data");
            Console.WriteLine("Collector unavailable, zero samples");
            await render;
            return;
        }
        if (fault is "loss" or "owner")
        {
            Require(await reader.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(15)) == null, "Unexpected data");
            Console.WriteLine("Broker lost, zero samples");
            if (fault == "owner")
            {
                reader.Dispose();
                using var retry = new NamedPipeClientStream(".",name,PipeDirection.InOut,
                    PipeOptions.Asynchronous,TokenImpersonationLevel.Identification);
                await retry.ConnectAsync(14000);
                using var result = new StreamReader(retry);
                await SelectPid(retry,self.Id);
                var status = await NextLine(result);
                Require(status is "occupied" or "absent","Invalid restart response");
                Require(await result.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(3)) == null,"Unexpected sample");
                Console.WriteLine($"Restart preflight returned {status}, zero samples");
            }
            await render;
            return;
        }
        while (await reader.ReadLineAsync() is string line)
        {
            Console.WriteLine(line);
            if (line == "trace complete") { await render; return; }
        }
        throw new IOException("No completion");
    }

    sealed class GuestBroker(string name, string sid, int session, bool hardware = false, int game = 0, long birth = 0, bool standalone = false, int verifier = 0, bool failures = false, bool recovery = false, string guestMode = "guest") : ServiceBase
    {
        protected override void OnStart(string[] args)
        {
            _ = Task.Run(async () => {
                using var log = File.AppendText(GuestDir + @"evidence\service.txt");
                log.AutoFlush = true;
                Console.SetOut(log);
                Console.SetError(log);
                try
                {
                    if (guestMode is "desktop-reconnect" or "desktop-stream")
                        await DesktopController(name,sid,session,game,birth,true,verifier,guestMode == "desktop-stream");
                    else if (recovery)
                    {
                        Require(verifier > 0 && args.Length == 1 && args[0] is "timer" or "guard" or "control",
                            "Missing recovery round");
                        CheckRestart(name,args[0]);
                        await BoundService(name,sid,session,verifier,args[0]).WaitAsync(TimeSpan.FromSeconds(25));
                        Require(args[0] == "control", "Missing broker interruption");
                        CheckRestart(name,"control");
                        Console.WriteLine("Restart control finished");
                    }
                    else if (verifier > 0)
                    {
                        foreach (var scenario in Scenarios(failures))
                            await BoundService(name, sid, session, verifier, scenario).WaitAsync(TimeSpan.FromSeconds(25));
                        Console.WriteLine("All verifier rounds finished");
                    }
                    else
                        await Observe(name, sid, session, hardware ? "hardware" : guestMode, game, birth, standalone).WaitAsync(TimeSpan.FromSeconds(45));
                }
                catch (Exception e) { Console.WriteLine(e); }
                finally { Stop(); }
            });
        }
    }

    static async Task Observe(string name, string sid, int session, string trial, int game = 0, long birth = 0, bool standalone = false)
    {
        using var self = Process.GetCurrentProcess();
        bool service = ViewerMode(trial) || RescueMode(trial) || trial is "guest" or "hardware" or "display" or "presents" or "crash-display" or "crash-presents" or "owned-display" or "owned-presents" or "owner-display" or "owner-presents";
        void Check(Process p, string role)
        {
            if (trial == "reference") Verify(p, Birth(p), role, true);
            else Rights(p, service, role, !service);
        }
        Check(self, "broker");
        var acl = new PipeSecurity();
        acl.AddAccessRule(new PipeAccessRule(new SecurityIdentifier(sid), PipeAccessRights.ReadWrite,
            System.Security.AccessControl.AccessControlType.Allow));
        if (service)
            acl.AddAccessRule(new PipeAccessRule(new SecurityIdentifier("S-1-5-19"), PipeAccessRights.FullControl,
                System.Security.AccessControl.AccessControlType.Allow));
        if (ViewerMode(trial)) { await ViewerTrial(name,trial,session,acl); return; }
        using var pipe = NamedPipeServerStreamAcl.Create(name, PipeDirection.InOut, 1, PipeTransmissionMode.Byte,
            PipeOptions.Asynchronous, 4096, 4096, acl);
        await pipe.WaitForConnectionAsync().WaitAsync(TimeSpan.FromSeconds(18));
        Require(GetNamedPipeClientProcessId(pipe.SafePipeHandle, out int pid) && pid > 0, "Unknown client");
        Require(GetNamedPipeClientSessionId(pipe.SafePipeHandle, out int actual) && actual == session, "Wrong session");
        using var reader = new StreamReader(pipe);
        using var writer = new StreamWriter(pipe) { AutoFlush = true };
        while (int.TryParse(await reader.ReadLineAsync(), out int request))
        {
            if (request != pid)
            {
                await writer.WriteLineAsync("refused");
                Console.WriteLine("Rejected non-self PID");
                continue;
            }
            // Self-only target. The fixture's launcher holds its process handle until it exits.
            using var verified = File.Open(ConsolePath, FileMode.Open, FileAccess.Read, FileShare.Read);
            Require(Convert.ToHexString(SHA256.HashData(verified)) == Pin, "Digest mismatch");
            if (RescueMode(trial) || trial is "owned-display" or "owned-presents" or "owner-display" or "owner-presents")
            {
                await OwnedTrial(name,trial,pid,writer);
                return;
            }
            if (trial is "crash-display" or "crash-presents")
            {
                await CollectorCrash(name,trial,pid,writer);
                return;
            }
            if (trial is "display" or "presents")
            {
                await JointLoss(self,name,trial,pid);
                throw new IOException("Expected broker interruption");
            }
            int baseline = await TrialPass(false, true);
            if (trial == "reference") Require(baseline > 0, "No positive PresentMon display control");
            else
            {
                int plain = await TrialPass(false, false);
                int presented = await TrialPass(true, false);
                if (trial != "guest") Console.WriteLine(
                    $"Result: typed intervals={baseline}, plain intervals={plain}, present-only rows={presented}");
            }
            if (game > 0)
            {
                await writer.WriteLineAsync("select game");
                Require(await reader.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(3)) == game.ToString(),
                    "Unexpected game selection");
                try
                {
                    using var selected = CheckGame(game, birth, sid, session, standalone);
                    int frames = await TrialPass(false, true, selected);
                    Console.WriteLine($"Game intervals={frames}");
                }
                catch (Win32Exception e) { Console.WriteLine($"Game refused: {e.Message} code={e.NativeErrorCode}"); }
                catch (InvalidOperationException e) { Console.WriteLine($"Game unavailable: {e.Message}"); }
            }
            await writer.WriteLineAsync("trace complete");
            Console.WriteLine("ETW trial complete");
            return;

            async Task<int> TrialPass(bool presentsOnly, bool frameType, SafeProcessHandle? selected = null)
            {
                int targetId = selected == null ? pid : game;
                if (selected != null) Require(Live(selected), "Game exited");
                Console.WriteLine($"Display tracking={!presentsOnly} frame type={frameType}");
                var trace = Name + "." + Guid.NewGuid().ToString("N");
                using var pm = Collect(targetId, trace, 5, presentsOnly: presentsOnly, frameType: frameType);
                var errors = pm.StandardError.ReadToEndAsync();
                var capture = pm.StandardOutput.ReadToEndAsync();
                Check(pm, "collector");
                if (selected == null && trial != "guest") await writer.WriteLineAsync("render");
                int flushes = 0, ticks = 0;
                uint lost = 0;
                var clock = Stopwatch.StartNew();
                while (!pm.HasExited && clock.Elapsed.TotalSeconds < 12)
                {
                    var q = Query(trace);
                    if (q.error == 0)
                    {
                        lost |= q.events | q.buffers;
                        if (!pm.HasExited && Query(trace, true).error == 0) flushes++;
                    }
                    if (clock.ElapsedMilliseconds >= ticks * 250) ticks++;
                    await Task.Delay(50);
                }
                Require(pm.HasExited, "Collector timeout");
                if (selected != null) Require(Live(selected), "Game exited, discard the pass");
                else if (trial != "guest")
                {
                    var evidence = await reader.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(4));
                    Console.WriteLine(evidence);
                    Require(evidence?.StartsWith("DXGI verified ") == true, "No independent display control");
                }
                string output = await capture, warnings = await errors;
                var lines = output.Split('\n', StringSplitOptions.TrimEntries | StringSplitOptions.RemoveEmptyEntries);
                var cols = lines.FirstOrDefault()?.Split(',') ?? [];
                int id = Array.IndexOf(cols,"ProcessID"), display = Array.IndexOf(cols,"DisplayedTime");
                int samples = 0, drops = 0;
                var after = Query(trace).error;
                Console.WriteLine($"exit={pm.ExitCode} flushes={flushes} lost={lost} after={after} mockTicks={ticks} PIDcolumn={id>=0} displayColumn={display>=0}");
                Console.WriteLine(warnings);
                Require(pm.ExitCode == 0 && flushes > 0 && after == 4201 && lost == 0 &&
                    !warnings.Contains("overflow",StringComparison.OrdinalIgnoreCase) &&
                    !warnings.Contains("lost",StringComparison.OrdinalIgnoreCase), "No reliable ETW trace");
                foreach (var line in lines.Skip(1))
                {
                    var row = line.Split(',');
                    Require(id >= 0 && row.Length == cols.Length && row[id] == targetId.ToString(), "Unexpected row");
                    if (presentsOnly) continue;
                    Require(display >= 0, "Missing display column");
                    if (row[display] == "NA") { drops++; continue; }
                    if (double.TryParse(row[display],out double ms) && double.IsFinite(ms) && ms > 0 && ++samples <= 3)
                        await writer.WriteLineAsync($"{(selected != null ? "game " : "")}displayed={ms}ms");
                }
                Console.WriteLine($"PID-matched rows={Math.Max(0, lines.Length-1)}");
                if (!presentsOnly) Console.WriteLine($"displayed={samples} undisplayed={drops}");
                return presentsOnly ? Math.Max(0, lines.Length-1) : samples;
            }
        }
    }

    static int Guest(string[] args)
    {
        if (args[0] == "guest-render") { RenderSeparate(args[1]).GetAwaiter().GetResult(); return 0; }
        if (args[0] == "guest-launch")
        {
            if (args.Length == 3 && args[2] == "viewer") return Filtered(args[1] + " viewer");
            if (args.Length == 3 && args[2] == "owner") return CrashClient(args[1],true);
            if (args.Length == 3 && args[2] == "crash") return CrashClient(args[1]);
            return Filtered(args[1] + (args.Length == 3 && args[2] == "loss" ? " loss" : ""));
        }
        if (args[0] == "guest-rescue")
        {
            Rescue(args[1],args[2]).GetAwaiter().GetResult();
            return Environment.ExitCode;
        }
        if (args[0] == "guest-owner-witness")
        {
            OwnerWitness(args[1],args[2],int.Parse(args[3])).GetAwaiter().GetResult();
            return 0;
        }
        if (args[0] == "guest-witness")
        {
            Witness(args[1],args[2],int.Parse(args[3])).GetAwaiter().GetResult();
            return 0;
        }
        if (args[0] == "guest-broker")
        {
            ServiceBase.Run(new GuestBroker(args[1], args[2], int.Parse(args[3]),
                guestMode: args.Length == 5 && (ViewerMode(args[4]) || RescueMode(args[4]) || args[4] is "display" or "presents" or "crash-display" or "crash-presents" or "owned-display" or "owned-presents" or "owner-display" or "owner-presents") ? args[4] : "guest")
                { ServiceName = GuestService, AutoLog = false });
            return 0;
        }
        Require(args[0] == "guest-client", "Unknown guest mode");
        using var log = File.CreateText(GuestDir + @"client\client.txt");
        log.AutoFlush = true;
        Console.SetOut(log);
        Console.SetError(log);
        try
        {
            if (args.Length == 3 && args[2] == "viewer") Viewer(args[1]).GetAwaiter().GetResult();
            else Scene(() => GuestClient(args[1],args.Length == 3 ? args[2] : ""));
        }
        catch (Exception e) { log.WriteLine(e); return 1; }
        return Environment.ExitCode;
    }
}

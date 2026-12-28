// Throwaway #224. Compare one hardware swap chain in every pass.
using System;
using System.Diagnostics;
using System.IO;
using System.IO.Pipes;
using System.Runtime.InteropServices;
using System.Security.Principal;
using System.Threading.Tasks;

static partial class Trial
{
    [DllImport("Display224.dll", ExactSpelling = true)]
    [DefaultDllImportSearchPaths(DllImportSearchPath.ApplicationDirectory | DllImportSearchPath.System32)]
    static extern int Hardware(out int presents, out int occluded, out int changes, out int resets);

    static async Task HardwareClient(string pipeName, int broker, int game = 0, long standaloneBirth = 0)
    {
        using var self = Process.GetCurrentProcess();
        Rights(self, false, "client");
        Denied();
        using var pipe = new NamedPipeClientStream(".", pipeName, PipeDirection.InOut,
            PipeOptions.Asynchronous, TokenImpersonationLevel.Identification);
        await pipe.ConnectAsync(8000);
        Require(GetNamedPipeServerProcessId(pipe.SafePipeHandle, out int server) && server == broker,
            "Wrong broker");
        using var reader = new StreamReader(pipe);
        using var writer = new StreamWriter(pipe) { AutoFlush = true };
        foreach (int bad in new[]{0,self.Id+1})
        {
            await writer.WriteLineAsync(bad.ToString());
            Require(await reader.ReadLineAsync() == "refused", "Unexpected target accepted");
        }
        await writer.WriteLineAsync(self.Id.ToString());
        while (await reader.ReadLineAsync() is string line)
        {
            if (line == "trace complete") return;
            if (line == "select game" && game > 0)
            {
                // Diagnostic only. The broker independently checks the same process.
                if (standaloneBirth > 0)
                {
                    using var identity = WindowsIdentity.GetCurrent();
                    try
                    {
                        using var window = CheckGame(game, standaloneBirth, identity.User!.Value, self.SessionId, true);
                        Console.WriteLine("Filtered client verified the separate window");
                    }
                    catch (Exception e) { Console.WriteLine($"Client identity check failed: {e.Message}"); }
                }
                await writer.WriteLineAsync(game.ToString());
                continue;
            }
            if (line != "render") { Console.WriteLine("Client received " + line); continue; }
            Require(SetThreadExecutionState(2) != 0, "Display request failed");
            int hr = Hardware(out int presents, out int occluded, out int changes, out int resets);
            var result = hr == 0 && presents > 1 && changes > 1 ? "verified" : "inconclusive";
            await writer.WriteLineAsync($"DXGI {result} hr={hr:X8} presents={presents} occluded={occluded} displayAdvances={changes} resets={resets}");
        }
        throw new IOException("Trial ended without completion");
    }

    static void Desktop(string trial)
    {
        Console.WriteLine($"Interactive trial={trial}");
        string name = "SOL224-" + Guid.NewGuid().ToString("N");
        using var self = Process.GetCurrentProcess();
        using var identity = WindowsIdentity.GetCurrent();
        var observe = Observe(name, identity.User!.Value, self.SessionId, trial);
        if (observe.IsFaulted) observe.GetAwaiter().GetResult();
        int code = Filtered($"{name} {self.Id}", "display-client");
        if (code != 0 && !observe.IsCompleted) throw new IOException($"Display client failed ({code})");
        observe.GetAwaiter().GetResult();
        Require(code == 0, "Client did not finish");
    }

    static int Display(string[] args)
    {
        bool streamMode = args[0] is "display-stream" or "display-stream-restricted" or
            "display-stream-read" or "display-stream-watch" or "display-stream-service";
        if (streamMode && args[^1] == "displayonly")
        {
            displayOnly = true;
            args = args[..^1];
        }
        if (streamMode && args[^1] is "wait" or "during")
        {
            flushMode = args[^1];
            args = args[..^1];
        }
        extended = streamMode && args[^1] == "extended";
        if (streamMode && args[^1] is "ack0" or "fixed0" or "ack200" or "fixed200" or "ack300" or "fixed300")
        {
            schedule = args[^1];
            fixedClock = schedule.StartsWith("fixed");
            holdMs = int.Parse(schedule[(fixedClock ? 5 : 3)..]);
        }
        Require(flushMode == null || schedule != null,"Flush comparison requires a schedule");
        Require(!displayOnly || flushMode != null,"Display-only trial requires row clocks");
        timing = schedule != null || extended || (streamMode && args[^1] == "timing");
        switch (args[0])
        {
            case "display-awake":
                // One display idle timer reset only. No persistent request or power plan change.
                Require(SetThreadExecutionState(2) != 0,"Display request failed");
                return 0;
            case "display-stream-service":
            case "display-reconnect-service":
                System.ServiceProcess.ServiceBase.Run(new GuestBroker(args[1],args[2],int.Parse(args[3]),
                    game:int.Parse(args[4]),birth:long.Parse(args[5]),verifier:int.Parse(args[6]),
                    guestMode:args[0] == "display-stream-service" ? "desktop-stream" : "desktop-reconnect")
                    { ServiceName = GuestService, AutoLog = false });
                return 0;
            case "display-stream":
            case "display-reconnect":
                return Filtered($"{Guid.NewGuid():N} {int.Parse(args[1])} {long.Parse(args[2])}{TimingArg}",
                    args[0] == "display-stream" ? "display-stream-restricted" : "display-restricted",true);
            case "display-stream-restricted":
            case "display-restricted":
                using (var identity = WindowsIdentity.GetCurrent())
                using (var process = Process.GetCurrentProcess())
                    DesktopController(args[1],identity.User!.Value,process.SessionId,int.Parse(args[2]),long.Parse(args[3]),false,
                        streaming:args[0] == "display-stream-restricted").GetAwaiter().GetResult();
                return 0;
            case "display-stream-watch":
            case "display-watch":
                Require(Guid.TryParseExact(args[1],"N",out _),"Expected comparison pipe");
                return Filtered($"{args[1]} {int.Parse(args[2])} {int.Parse(args[3])} {long.Parse(args[4])}{TimingArg}",
                    args[0] == "display-stream-watch" ? "display-stream-read" : "display-read");
            case "display-stream-read":
            case "display-read":
                DesktopView(args[1],int.Parse(args[2]),int.Parse(args[3]),long.Parse(args[4]),
                    args[0] == "display-stream-read").GetAwaiter().GetResult();
                return 0;
            case "display-occupied":
                OccupiedRecovery(int.Parse(args[1]),long.Parse(args[2])).GetAwaiter().GetResult();
                return 0;
            case "display-peer":
                IndependentPeer(args[1],int.Parse(args[2]),long.Parse(args[3]),
                    args.Length == 5 && args[4] == "recovery" ? 25 : 18).GetAwaiter().GetResult();
                return 0;
            case "display-guardian":
                Guardian(args[1],args[2],int.Parse(args[3]),int.Parse(args[4]),long.Parse(args[5]))
                    .GetAwaiter().GetResult();
                return 0;
            case "display-authorize":
                Require(Guid.TryParseExact(args[1],"N",out _), "Expected fresh pipe");
                return Filtered($"{args[1]} {int.Parse(args[2])} {long.Parse(args[3])}" +
                    (args.Length == 5 && args[4] is "failures" or "recovery" ? " " + args[4] : ""), "display-verifier");
            case "display-verifier":
                bool recovery = args.Length == 5 && args[4] == "recovery";
                foreach (var scenario in recovery ? new[]{"timer","guard","control"} : Scenarios(args.Length == 5 && args[4] == "failures"))
                    DesktopVerifier(args[1],int.Parse(args[2]),long.Parse(args[3]),scenario,recovery).GetAwaiter().GetResult();
                return 0;
            case "display-request":
                RequestWindow(args[1],int.Parse(args[2]),int.Parse(args[3]),long.Parse(args[4]),args[5]).GetAwaiter().GetResult();
                return 0;
            case "display-bound-service":
                System.ServiceProcess.ServiceBase.Run(new GuestBroker(args[1],args[2],int.Parse(args[3]),
                    verifier: int.Parse(args[4]), failures: args.Length == 6 && args[5] == "failures",
                    recovery: args.Length == 6 && args[5] == "recovery")
                    { ServiceName = GuestService, AutoLog = false });
                return 0;
            case "display-window":
                return GameReference(int.Parse(args[1]), long.Parse(args[2]), true);
            case "display-game":
                return GameReference(int.Parse(args[1]), long.Parse(args[2]));
            case "display-desktop":
                Desktop("reference");
                return Filtered("local", "display-filtered", true);
            case "display-filtered":
                Desktop("filtered");
                return 0;
            case "display-client":
                HardwareClient(args[1], int.Parse(args[2]), args.Length > 3 ? int.Parse(args[3]) : 0,
                    args.Length > 4 ? long.Parse(args[4]) : 0).GetAwaiter().GetResult();
                return 0;
            case "display-launch":
                Require(Guid.TryParseExact(args[1],"N",out _) && int.Parse(args[2]) > 0, "Bad guest parameters");
                return Filtered($"{args[1]} {int.Parse(args[2])} {(args.Length > 3 ? int.Parse(args[3]) : 0)} {(args.Length > 4 ? long.Parse(args[4]) : 0)}", "display-client");
            case "display-window-service":
            case "display-service":
                System.ServiceProcess.ServiceBase.Run(new GuestBroker(args[1], args[2], int.Parse(args[3]), true,
                    args.Length == 6 ? int.Parse(args[4]) : 0, args.Length == 6 ? long.Parse(args[5]) : 0,
                    args[0] == "display-window-service")
                    { ServiceName = GuestService, AutoLog = false });
                return 0;
            default: throw new ArgumentException("Unknown display mode");
        }
    }
}

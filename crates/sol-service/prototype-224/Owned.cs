// Disposable #224. A service controls ETW. The modified console opens a reader only.
using System;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Threading.Tasks;

static partial class Trial
{
    [DllImport(GuestDir + "Providers224.dll", ExactSpelling=true)]
    static extern uint Configure224(ulong control, ref Guid session, int display);

    static FileStream PinBuild(string file,string folder = GuestDir)
    {
        var pin = File.Open(folder + file,FileMode.Open,FileAccess.Read,FileShare.Read);
        Require(Convert.ToHexString(SHA256.HashData(pin)) == File.ReadAllText(folder + file + ".sha256"),
            "Guest build changed");
        return pin;
    }

    static byte[] Properties()
    {
        // The same x64 EVENT_TRACE_PROPERTIES layout used in Query.
        var p = new byte[4224];
        BitConverter.GetBytes(p.Length).CopyTo(p,0);
        BitConverter.GetBytes(2168).CopyTo(p,112);
        BitConverter.GetBytes(120).CopyTo(p,116);
        return p;
    }

    static async Task OwnedTrial(string name, string mode, int target, StreamWriter client)
    {
        DisposableOnly(name,mode);
        using var self = Process.GetCurrentProcess();
        bool rescue = RescueMode(mode);
        bool ownerLoss = rescue || mode is "owner-display" or "owner-presents";
        Require(self.SessionId == 0 && (ownerLoss || mode is "owned-display" or "owned-presents"),"Guest only");
        using var code = PinBuild("Providers224.dll");
        using var binary = PinBuild("Reader224.exe");
        bool display = mode is "owned-display" or "owner-display" or "rescue-display" or "gap-display";
        string trace = RecoveryTrace(name,"guard"), competing = Name + ".Peer." + name;
        if (ownerLoss && File.Exists(ExitMarker))
        {
            await OwnerRestart(name,target,client,rescue);
            return;
        }
        using var peer = ownerLoss
            ? Start(Environment.ProcessPath!,true,"guest-owner-witness",name,mode,target.ToString())
            : Collect(target,competing,12,presentsOnly:true);
        var peerCsv = peer.StandardOutput.ReadToEndAsync();
        var peerErrors = peer.StandardError.ReadToEndAsync();
        Rights(peer,true,ownerLoss ? "observer" : "stock peer");
        var total = Stopwatch.StartNew();
        while (!peer.HasExited && Query(competing).error != 0 && total.ElapsedMilliseconds < 2000)
            await Task.Delay(25);
        CheckRestart(name,"initial");

        async Task Pass(bool crash)
        {
            string phase = crash ? "crash" : "restart";
            // Check occupancy before the atomic start. Never adopt a handle on failure.
            var args = CaptureArgs(target,trace,crash ? 5 : 2,presentsOnly:!display);
            var p = Properties();
            Guid identity = Guid.NewGuid();
            identity.ToByteArray().CopyTo(p,24);
            BitConverter.GetBytes(1u).CopyTo(p,40); // QPC
            BitConverter.GetBytes(0x20000u).CopyTo(p,44); // traced GUID
            BitConverter.GetBytes(64u).CopyTo(p,48);
            BitConverter.GetBytes(256u).CopyTo(p,52);
            BitConverter.GetBytes(1024u).CopyTo(p,56);
            BitConverter.GetBytes(0x100u).CopyTo(p,64); // real time
            uint result = StartTraceW(out ulong control,trace,p);
            Require(result == 0 && control != 0,$"StartTrace failed {result}");
            var cleanup = new Stopwatch();
            uint loss = 0;
            void VerifyOwner()
            {
                var state = Properties();
                uint status = ControlTraceW(control,null!,state,0);
                Require(status == 0 && new Guid(state.AsSpan(24,16)) == identity,
                    $"Cannot confirm session GUID on original control handle, status={status}");
                loss |= BitConverter.ToUInt32(state,88) | BitConverter.ToUInt32(state,96) | BitConverter.ToUInt32(state,100);
            }
            try
            {
                VerifyOwner();
                RefuseOccupied(name,trace,target);
                Guid providerId = identity;
                uint enabled = Configure224(control,ref providerId,display ? 1 : 0);
                Require(enabled == 0,$"Provider configuration failed {enabled}");
                using var helper = rescue ? StartRescue(name,mode,self,control,identity) : null;
                if (rescue) await Marker(Armed,2000);
                using var child = Start(GuestDir+"Reader224.exe",true,args);
                var csv = child.StandardOutput.ReadToEndAsync();
                var errors = ownerLoss ? ReadDxgiMarker(child,target) : child.StandardError.ReadToEndAsync();
                Rights(child,true,"attached reader");
                if (ownerLoss)
                    File.WriteAllText(Participants,$"{self.Id} {Birth(self)} {child.Id} {Birth(child)} {identity:N} {target}");
                var active = Stopwatch.StartNew();
                int flushes = 0;
                // Continue flushing while waiting for the first selected event.
                // Leave time to verify a live reader before its five-second deadline.
                while (!child.HasExited && (active.ElapsedMilliseconds < (crash ? 1800 : 5000) ||
                    (ownerLoss && !errors.IsCompleted && active.ElapsedMilliseconds < 4000)))
                {
                    VerifyOwner();
                    Require(!peer.HasExited && Query(competing).error == 0,"Lost peer");
                    Require(ControlTraceW(control,null!,Properties(),3) == 0,"Flush failed");
                    flushes++;
                    await Task.Delay(50);
                }
                if (crash && !child.HasExited)
                {
                    if (ownerLoss)
                    {
                        Require(errors.IsCompleted && await errors == "ready" && File.Exists(ExitMarker),
                            "Missing target events or observer");
                        VerifyOwner();
                        Require(helper == null || !helper.HasExited,"Lost cleanup helper");
                        Require(!child.HasExited && !peer.HasExited && Query(competing).error == 0,"Lost reader or peer");
                        Console.WriteLine($"Target DXGI received. Service exiting without stop, flushes={flushes}");
                        Environment.Exit(SimulatedExit);
                    }
                    Require(child.Id != peer.Id && flushes > 0,"Invalid child");
                    child.Kill();
                }
                Require(child.WaitForExit(2000),"Reader timeout");
                cleanup.Start();
                VerifyOwner();
                Console.WriteLine($"{phase} reader exit={child.ExitCode} service trace still live flushes={flushes}");
                Require(crash ? child.ExitCode == -1 : child.ExitCode == 0,"Unexpected reader exit");
                if (crash) await client.WriteLineAsync("collector unavailable");
                var diagnostics = await errors;
                var lines = (await csv).Split('\n',StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries);
                int id = Array.IndexOf(lines.FirstOrDefault()?.Split(',') ?? [],"ProcessID");
                int rows = Math.Max(0,lines.Length-1);
                Console.WriteLine($"{phase} reader rows={rows} target DXGI={diagnostics.Contains($"SOL224 DXGI {target}")}");
                if (!diagnostics.Contains($"SOL224 DXGI {target}")) Console.WriteLine(diagnostics);
                Require(diagnostics.Split('\n').Any(s=>s.Trim() == $"SOL224 DXGI {target}") &&
                    !diagnostics.Contains("lost",StringComparison.OrdinalIgnoreCase) &&
                    !diagnostics.Contains("overflow",StringComparison.OrdinalIgnoreCase),
                    "Missing target events or reader loss");
                if (!crash)
                    Require((display || rows > 0) && lines.Skip(1).All(l => id >= 0 && l.Split(',')[id] == target.ToString()),
                        "No usable restart control");
            }
            finally
            {
                VerifyOwner();
                var final = Properties();
                uint stop = ControlTraceW(control,null!,final,1);
                loss |= BitConverter.ToUInt32(final,88) | BitConverter.ToUInt32(final,96) | BitConverter.ToUInt32(final,100);
                uint after = Query(trace).error;
                Console.WriteLine($"{phase} handle stop={stop} after={after} exit to absence check={cleanup.ElapsedMilliseconds} ms loss={loss} peer={Query(competing).error}");
                Require(stop == 0 && after == 4201 && loss == 0,"Cleanup or evidence failure");
            }
            CheckRestart(name,phase);
        }

        await Pass(true);
        await Pass(false);
        Require(peer.WaitForExit(14000),"Peer timeout");
        var peerLines = (await peerCsv).Split('\n',StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries);
        int pid = Array.IndexOf(peerLines.FirstOrDefault()?.Split(',') ?? [],"ProcessID");
        var warnings = await peerErrors;
        Console.WriteLine($"Peer rows={peerLines.Length-1} exit={peer.ExitCode} elapsed={total.ElapsedMilliseconds} ms after={Query(competing).error}");
        Require(peer.ExitCode == 0 && total.ElapsedMilliseconds >= 11500 && Query(competing).error == 4201 &&
            pid >= 0 && peerLines.Length > 1 && peerLines.Skip(1).All(l=>l.Split(',')[pid] == target.ToString()) &&
            !warnings.Contains("lost",StringComparison.OrdinalIgnoreCase) && !warnings.Contains("overflow",StringComparison.OrdinalIgnoreCase),
            "Peer interrupted or unreliable");
        Console.WriteLine("Service ownership confirmed");
    }
}

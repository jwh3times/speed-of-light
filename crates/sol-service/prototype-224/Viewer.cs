// Disposable #224. One restricted controller, two viewer connections and a separate WARP target.
using System;
using System.Diagnostics;
using System.IO;
using System.IO.Pipes;
using System.Linq;
using System.Security.Cryptography;
using System.Security.Principal;
using System.Text;
using System.Threading.Tasks;

static partial class Trial
{
    static bool ViewerMode(string mode) => mode is "viewer-display" or "viewer-presents";

    static async Task<NamedPipeClientStream> JoinViewer(string name)
    {
        var pipe = new NamedPipeClientStream(".",name,PipeDirection.InOut,
            PipeOptions.Asynchronous,TokenImpersonationLevel.Identification);
        await pipe.ConnectAsync(10000);
        return pipe;
    }

    static async Task RenderSeparate(string name)
    {
        using var log = File.CreateText(GuestDir + @"client\renderer.txt");
        log.AutoFlush = true;
        Console.SetOut(log);
        using var self = Process.GetCurrentProcess();
        Rights(self,false,"renderer");
        using var target = await JoinViewer(name + ".target");
        await target.WriteAsync(Encoding.UTF8.GetBytes($"{self.Id}\n"));
        int result = RenderTrial(out int good,out int hidden);
        Console.WriteLine($"Separate WARP pid={self.Id} result=0x{result:X8} successfulPresents={good} occluded={hidden}");
        Require(result >= 0 && good > 0,"No separate WARP workload");
    }

    static async Task Viewer(string name)
    {
        using var self = Process.GetCurrentProcess();
        Rights(self,false,"viewer");
        Denied();
        using var target = Start(Environment.ProcessPath!,false,"guest-render",name);
        try
        {
            using (var first = await JoinViewer(name))
            using (var read = new StreamReader(first))
            {
                await first.WriteAsync(Encoding.UTF8.GetBytes($"0\n{self.Id}\n{target.Id}\n"));
                Require(await NextLine(read) == "refused" && await NextLine(read) == "refused","Wrong PID accepted");
                Require(await NextLine(read,8) == "active" && !target.HasExited,"No live target");
            }
            Console.WriteLine("Viewer pipe closed while target was active");
            using var next = await JoinViewer(name + ".next");
            using var reader = new StreamReader(next);
            Require(await NextLine(reader) == "closed" && !target.HasExited,"No confirmed stop");
            // Leave a measurable interval for the independent peer before requesting again.
            await Task.Delay(500);
            await next.WriteAsync(Encoding.UTF8.GetBytes($"{target.Id}\n"));
            Require(await NextLine(reader,8) == "complete" && !target.HasExited,"No restart confirmation");
            Require(await reader.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(3)) == null,"Unexpected sample");
            Console.WriteLine("Confirmed stop before fresh request and completion");
        }
        finally
        {
            Require(target.WaitForExit(25000),"Renderer timeout");
            Console.WriteLine(File.ReadAllText(GuestDir + @"client\renderer.txt"));
        }
        Require(target.ExitCode == 0,"Renderer failed");
    }

    static async Task ViewerTrial(string name, string mode, int session, PipeSecurity acl,
        int window = 0, long birth = 0, bool service = true, int expected = 0, bool streaming = false)
    {
        bool desktop = window > 0;
        if (!desktop) DisposableOnly(name,mode);
        using var self = Process.GetCurrentProcess();
        Require((desktop || self.SessionId == 0) && ViewerMode(mode),"Wrong trial mode");
        using var stock = File.Open(ConsolePath,FileMode.Open,FileAccess.Read,FileShare.Read);
        Require(Convert.ToHexString(SHA256.HashData(stock)) == Pin,"Peer digest mismatch");
        string folder = desktop ? AppContext.BaseDirectory : GuestDir;
        using var code = PinBuild("Providers224.dll",folder);
        using var binary = PinBuild("Reader224.exe",folder);
        bool display = mode == "viewer-display";
        string trace = RecoveryTrace(name,"guard"), other = Name + ".Peer." + name;
        static double Now() => Stopwatch.GetTimestamp() * 1000.0 / Stopwatch.Frequency;
        NamedPipeServerStream Listen(string suffix) => NamedPipeServerStreamAcl.Create(name + suffix,
            PipeDirection.InOut,1,PipeTransmissionMode.Byte,PipeOptions.Asynchronous,4096,4096,acl);
        async Task<int> Accept(NamedPipeServerStream pipe)
        {
            await pipe.WaitForConnectionAsync().WaitAsync(TimeSpan.FromSeconds(10));
            Require(GetNamedPipeClientProcessId(pipe.SafePipeHandle,out int pid) && pid > 0 &&
                GetNamedPipeClientSessionId(pipe.SafePipeHandle,out int actual) && actual == session,"Unverified caller");
            return pid;
        }
        using var registration = Listen(".target");
        using var first = Listen("");
        int registered = await Accept(registration);
        if (desktop && service) Require(registered == expected,"Untrusted desktop viewer");
        int target = desktop ? window : registered;
        using var targetInput = new StreamReader(registration);
        Require(await NextLine(targetInput) == (desktop ? $"{window} {birth}" : target.ToString()),"Invalid renderer registration");
        var targetGone = targetInput.ReadLineAsync();
        int viewer = await Accept(first);
        Require(viewer != target && (!desktop || viewer == registered),"Expected the verified viewer");
        using var input = new StreamReader(first);
        for (int i = 0; i < 2; ++i)
        {
            Require(await NextLine(input) != target.ToString(),"Expected negative control");
            await first.WriteAsync("refused\n"u8.ToArray());
        }
        Require(await NextLine(input) == target.ToString() && !targetGone.IsCompleted,"Wrong target");
        Console.WriteLine($"controller={self.Id} viewer={viewer} renderer={target} display={display}");
        using var peer = Collect(target,other,extended ? 26 : 14,presentsOnly:true);
        var csv = peer.StandardOutput.ReadToEndAsync();
        var diagnostics = peer.StandardError.ReadToEndAsync();
        Rights(peer,service,"stock peer",!service);
        var wait = Stopwatch.StartNew();
        while (!peer.HasExited && Query(other).error != 0 && wait.ElapsedMilliseconds < 2000)
            await Task.Delay(25);
        Guid peerId = CurrentId(other);
        void CheckPeer() => Require(!targetGone.IsCompleted && !peer.HasExited && CurrentId(other) == peerId,
            "Renderer left or independent capture changed");
        double disconnected = 0, restarted = 0, finished = 0;
        async Task Pass(bool initial,NamedPipeServerStream channel,StreamReader commands)
        {
            CheckPeer();
            CheckRestart(name,initial ? "first" : "fresh");
            int seconds = extended ? 12 : streaming ? 6 : desktop ? (initial ? 6 : 4) : (initial ? 4 : 2);
            var args = CaptureArgs(target,trace,seconds,presentsOnly:!display,frameType:!displayOnly);
            var p = Properties();
            Guid id = Guid.NewGuid();
            id.ToByteArray().CopyTo(p,24);
            BitConverter.GetBytes(1u).CopyTo(p,40);
            BitConverter.GetBytes(0x20000u).CopyTo(p,44);
            BitConverter.GetBytes(64u).CopyTo(p,48);
            BitConverter.GetBytes(256u).CopyTo(p,52);
            BitConverter.GetBytes(1024u).CopyTo(p,56);
            BitConverter.GetBytes(0x100u).CopyTo(p,64);
            uint result = StartTraceW(out ulong control,trace,p);
            Require(result == 0 && control != 0,$"Exclusive start failed {result}");
            double started = Now();
            if (!initial) restarted = started;
            uint loss = 0;
            void Verify()
            {
                var state = Properties();
                Require(ControlTraceW(control,null!,state,0) == 0 && new Guid(state.AsSpan(24,16)) == id,
                    "Uncertain ownership. No takeover.");
                loss |= BitConverter.ToUInt32(state,88) | BitConverter.ToUInt32(state,96) | BitConverter.ToUInt32(state,100);
            }
            Process? child = null;
            var stream = streaming ? new StreamQueue(started,timing && initial ? registration : null) : null;
            Task<string>? rows = null, errors = null;
            try
            {
                Verify();
                RefuseOccupied(name,trace,target);
                Guid provider = id;
                uint enabled = desktop ? DesktopProviders(control,ref provider,displayOnly ? 2 : 1) : Configure224(control,ref provider,display ? 1 : 0);
                Require(enabled == 0,"Providers failed");
                child = Start(folder+"Reader224.exe",true,args);
                var samples = new TaskCompletionSource<string>(TaskCreationOptions.RunContinuationsAsynchronously);
                rows = desktop ? DesktopRows(child.StandardOutput,target,started,samples,stream) : child.StandardOutput.ReadToEndAsync();
                var marker = new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
                async Task<string> Drain()
                {
                    var log = new StringBuilder();
                    while (await child.StandardError.ReadLineAsync() is string line)
                    {
                        if (line.Trim() == $"SOL224 DXGI {target}") marker.TrySetResult(true);
                        log.AppendLine(line);
                    }
                    return log.ToString();
                }
                errors = Drain();
                Rights(child,service,"attached reader",!service);
                bool delivered = !desktop;
                var active = Stopwatch.StartNew();
                void PollCapture()
                {
                    double loop = Now();
                    Verify();
                    CheckPeer();
                    double flush = Now();
                    Require(ControlTraceW(control,null!,Properties(),3) == 0,"Flush failed");
                    stream?.Poll(loop,flush,Now());
                }
                while (!child.HasExited && active.ElapsedMilliseconds < (extended ? 13000 : desktop ? 7500 : 5000))
                {
                    PollCapture();
                    if (stream != null)
                    {
                        if (rows.IsFaulted) await rows;
                        if (marker.Task.IsCompleted && stream.Ready(active.ElapsedMilliseconds) &&
                            !await stream.Dispatch(channel,commands,active,PollCapture)) break;
                        await Task.Delay(10);
                        continue;
                    }
                    if (!delivered && samples.Task.IsCompleted && marker.Task.IsCompleted)
                    {
                        string batch = await samples.Task;
                        await channel.WriteAsync(Encoding.UTF8.GetBytes((initial ? "first " : "fresh ") + batch + "\n"));
                        Require(await NextLine(commands,2) == "received" && !child.HasExited,"No live viewer receipt");
                        Console.WriteLine($"initial={initial} acknowledged {batch} ms at {active.ElapsedMilliseconds} ms");
                        delivered = true;
                    }
                    if (initial && delivered && marker.Task.IsCompleted && active.ElapsedMilliseconds >= 1400) break;
                    await Task.Delay(50);
                }
                Require(marker.Task.IsCompleted,"No selected DXGI event");
                if (stream == null && !delivered && rows.IsCompleted) await rows;
                Require(delivered || stream != null,"Missing live displayed intervals");
                if (stream != null)
                {
                    Require(stream.Cut > 0 && !child.HasExited,"Expected withdrawal while reader active");
                    if (initial) disconnected = stream.Cut;
                }
                else if (initial)
                {
                    await first.WriteAsync("active\n"u8.ToArray());
                    Require(await input.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(2)) == null &&
                        !child.HasExited && !targetGone.IsCompleted,"Expected viewer EOF during capture");
                    disconnected = Now();
                }
                else Require(child.HasExited && child.ExitCode == 0,"Fresh reader timeout");
            }
            finally
            {
                Verify();
                var final = Properties();
                uint stop = ControlTraceW(control,null!,final,1);
                loss |= BitConverter.ToUInt32(final,88) | BitConverter.ToUInt32(final,96) | BitConverter.ToUInt32(final,100);
                uint after = Query(trace).error;
                if (!initial) finished = Now();
                if (stream != null && !initial && stream.Cut > 0)
                    Console.WriteLine($"Exit notification to absence check={finished-stream.Cut:F2} ms");
                Console.WriteLine($"initial={initial} handle stop={stop} after={after} loss={loss}");
                if (initial && disconnected > 0) Console.WriteLine($"Viewer EOF to absence check={Now()-disconnected:F2} ms");
                Require(stop == 0 && after == 4201 && loss == 0,"Unconfirmed cleanup or loss. No retry.");
                if (schedule != null) stream?.ReportPolling();
                if (flushMode != null && errors != null)
                {
                    // Wait for the last iteration only after the owned trace has stopped.
                    var transcript = await errors.WaitAsync(TimeSpan.FromSeconds(5));
                    double previous = started;
                    int count = 0;
                    foreach (string line in transcript.Split('\n',StringSplitOptions.TrimEntries))
                    {
                        if (!line.StartsWith("SOL224 LOOP ")) continue;
                        var fields = line.Split(' ').Skip(2).Select(long.Parse).ToArray();
                        Require(fields.Length == 8 && fields[4] >= 0 && fields[5] >= 0 && fields[7] is >= 0 and <= 7,"Invalid dequeue snapshot");
                        var times = fields.Take(4).Select(t=>t*1000.0/Stopwatch.Frequency).ToArray();
                        foreach (double t in times)
                        {
                            Require(t >= previous,"Invalid output clock");
                            previous = t;
                        }
                        Console.WriteLine($"LoopClock {times[0]-started:F4} {times[1]-started:F4} {times[2]-started:F4} {times[3]-started:F4} {fields[4]} {fields[5]} {fields[6]} {fields[7]}");
                        Require(fields[6] == 0,"Reader ring overflow");
                        count++;
                    }
                    Require(count > 0,"Missing reader loop clocks");
                }
            }
            using (child)
            {
                Require(child.WaitForExit(5500) && child.ExitCode == 0,"Reader did not finish normally");
                var warnings = await errors;
                var lines = (await rows).Split('\n',StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries);
                int pid = Array.IndexOf(lines.FirstOrDefault()?.Split(',') ?? [],"ProcessID");
                stream?.Report();
                Console.WriteLine($"initial={initial} reader rows={Math.Max(0,lines.Length-1)} DXGI confirmed, reader exit={child.ExitCode}");
                Require(!warnings.Contains("lost",StringComparison.OrdinalIgnoreCase) &&
                    !warnings.Contains("overflow",StringComparison.OrdinalIgnoreCase) &&
                    (display || lines.Length > 1) && lines.Skip(1).All(l=>pid >= 0 && l.Split(',')[pid] == target.ToString()),
                    "Reader loss or wrong target");
            }
            CheckPeer();
        }

        await Pass(true,first,input);
        using (var next = Listen(".next"))
        {
            Require(await Accept(next) == viewer,"Unexpected viewer");
            using var request = new StreamReader(next);
            CheckRestart(name,"before request");
            await next.WriteAsync("closed\n"u8.ToArray());
            Require(await NextLine(request) == target.ToString(),"Expected fresh selection");
            await Pass(false,next,request);
            await next.WriteAsync("complete\n"u8.ToArray());
        }
        Require(peer.WaitForExit(16000) && peer.ExitCode == 0 && Query(other).error == 4201 &&
            Query(trace).error == 4201 && !targetGone.IsCompleted,"Final cleanup failed");
        string warnings = await diagnostics;
        var lines = (await csv).Split('\n',StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries);
        int pid = Array.IndexOf(lines[0].Split(','),"ProcessID"), qpc = Array.IndexOf(lines[0].Split(','),"CPUStartQPCTime");
        Console.WriteLine(lines[0]);
        Require(pid >= 0 && qpc >= 0 && !warnings.Contains("lost",StringComparison.OrdinalIgnoreCase) &&
            !warnings.Contains("overflow",StringComparison.OrdinalIgnoreCase),"Peer evidence unavailable");
        var times = lines.Skip(1).Select(l=>{
            var row = l.Split(',');
            Require(row[pid] == target.ToString(),"Wrong peer target");
            return double.Parse(row[qpc]);
        }).Order().ToArray();
        int before = times.Count(t=>t < disconnected), between = times.Count(t=>t >= disconnected && t < restarted);
        int during = times.Count(t=>t >= restarted && t < finished), after = times.Count(t=>t >= finished);
        Console.WriteLine($"Peer rows={times.Length} before={before} between={between} during={during} after={after} max gap={times.Zip(times.Skip(1),(a,b)=>b-a).Max():F2} ms");
        Require(before > 0 && between > 0 && during > 0 && (streaming || after > 0),"Peer coverage incomplete");
        if (desktop) await registration.WriteAsync("finished\n"u8.ToArray());
        Console.WriteLine("Viewer trial complete, independent capture unchanged");
    }
}

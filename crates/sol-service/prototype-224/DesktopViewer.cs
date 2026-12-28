// Throwaway #224. Only the standalone window selected at startup can be observed.
using System;
using System.Diagnostics;
using System.IO;
using System.IO.Pipes;
using System.Linq;
using System.Runtime.InteropServices;
using System.Security.Principal;
using System.Text;
using System.Threading.Tasks;

static partial class Trial
{
    [DllImport("Providers224.dll", EntryPoint="Configure224", ExactSpelling=true)]
    [DefaultDllImportSearchPaths(DllImportSearchPath.ApplicationDirectory | DllImportSearchPath.System32)]
    static extern uint DesktopProviders(ulong control, ref Guid session, int display);

    // Keep draining after the three live samples. Never send rows received after disconnect.
    static async Task<string> DesktopRows(StreamReader csv, int target, double start,
        TaskCompletionSource<string> samples, StreamQueue? stream = null)
    {
        try
        {
            string title = await NextLine(csv,6);
            var output = new StringBuilder().AppendLine(title);
            var header = title.Split(',');
            int latency = Array.IndexOf(header,"DisplayLatency");
            int begin = Array.IndexOf(header,"Sol224BeginQpc"), end = Array.IndexOf(header,"Sol224EndQpc");
            Require(flushMode == null || (begin >= 0 && end >= 0),"Rebuild the desktop reader with row clocks");
            if (flushMode != null)
            {
                bool typed = header.Contains("FrameType");
                Require(typed != displayOnly,"Unexpected frame classification mode");
                Console.WriteLine($"Reader frame type column={typed}");
            }
            Require(!timing || latency >= 0,"Missing display latency");
            int pid = Array.IndexOf(header,"ProcessID"), time = Array.IndexOf(header,"CPUStartQPCTime"),
                duration = Array.IndexOf(header,"DisplayedTime"), chain = Array.IndexOf(header,"SwapChainAddress");
            Require(new[]{pid,time,duration,chain}.All(i=>i >= 0),"Missing display column");
            var batch = new string[3];
            int displayed = 0, missing = 0;
            string? surface = null;
            while (await csv.ReadLineAsync() is string line)
            {
                double arrival = ClockMs();
                output.AppendLine(line);
                var row = line.Split(',');
                Require(row.Length == header.Length && row[pid] == target.ToString(),"Wrong target or schema");
                surface ??= row[chain];
                Require(row[chain] == surface,"Unexpected second surface");
                if (row[duration] == "NA") { missing++; continue; }
                double ms = double.Parse(row[duration]), tick = double.Parse(row[time]);
                Require(double.IsFinite(ms) && ms > 0 && double.IsFinite(tick) && tick >= start,"Invalid or stale row");
                double writerStart = 0, writerEnd = 0;
                if (flushMode != null)
                {
                    writerStart = long.Parse(row[begin]) * 1000.0 / Stopwatch.Frequency;
                    writerEnd = long.Parse(row[end]) * 1000.0 / Stopwatch.Frequency;
                    Require(start <= writerStart && writerStart <= writerEnd && writerEnd <= arrival,"Writer clock ordering");
                }
                stream?.Add(row[time],row[duration],arrival,timing ? double.Parse(row[latency]) : 0,writerStart,writerEnd);
                if (displayed < batch.Length) batch[displayed] = row[duration];
                if (++displayed == batch.Length) samples.TrySetResult(string.Join(" ",batch));
            }
            Console.WriteLine($"Displayed={displayed} undisplayed={missing}");
            Require(displayed >= 3,"Insufficient displayed intervals");
            return output.ToString();
        }
        catch (Exception e) { samples.TrySetException(e); throw; }
    }

    static async Task DesktopView(string name,int broker,int target,long birth,bool streaming = false)
    {
        using var self = Process.GetCurrentProcess();
        using var who = WindowsIdentity.GetCurrent();
        Rights(self,false,"viewer");
        Denied();
        using var game = CheckGame(target,birth,who.User!.Value,self.SessionId,true);
        if (displayOnly)
        {
            // Exercise the real target token with one incorrect expectation at a time.
            void Reject(int pid,long created,string sid,int session,string reason)
            {
                try
                {
                    using var rejected = CheckGame(pid,created,sid,session,true,quiet:true);
                }
                catch (InvalidOperationException e) when (e.Message == reason)
                {
                    Console.WriteLine($"Refused before selection: {reason}");
                    return;
                }
                throw new InvalidOperationException("Invalid selection succeeded");
            }
            string sid = who.User.Value;
            Reject(0,birth,sid,self.SessionId,"Missing game identity");
            Reject(target,birth-1,sid,self.SessionId,"Exited or reused game PID");
            Reject(self.Id,Birth(self),sid,self.SessionId,"Unexpected game image");
            Reject(target,birth,"S-1-5-19",self.SessionId,"Game owner mismatch");
            Reject(target,birth,sid,0,"Game session mismatch");
        }
        if (broker == 0)
        {
            Require(AppContext.BaseDirectory == GuestDir,"Expected protected trial folder");
            var timer = Stopwatch.StartNew();
            while (broker == 0 && timer.Elapsed.TotalSeconds < 12)
            {
                await Task.Delay(100);
                if (!File.Exists(GuestDir+"status.txt")) continue;
                string ready = File.ReadAllText(GuestDir+"status.txt");
                if (ready.StartsWith($"ready {name} ")) broker = int.Parse(ready.Split(' ')[2]);
            }
            Require(broker > 0,"No trusted startup record");
        }
        async Task<NamedPipeClientStream> Join(string suffix)
        {
            var pipe = await JoinViewer(name+suffix);
            Require(GetNamedPipeServerProcessId(pipe.SafePipeHandle,out int id) && id == broker &&
                Live(game),"Unverified controller or exited target");
            return pipe;
        }
        using var monitor = await Join(".target");
        await monitor.WriteAsync(Encoding.UTF8.GetBytes($"{target} {birth}\n"));
        using var complete = new StreamReader(monitor);
        foreach (bool first in new[]{true,false})
        {
            using var pipe = await Join(first ? "" : ".next");
            using var input = new StreamReader(pipe);
            if (first)
            {
                await pipe.WriteAsync(Encoding.UTF8.GetBytes($"0\n{self.Id}\n"));
                Require(await NextLine(input) == "refused" && await NextLine(input) == "refused","Invalid selection");
            }
            else
            {
                Require(await NextLine(input,8) == "closed","No confirmed stop");
                await Task.Delay(500);
            }
            Require(Live(game),"Target exited");
            double selected = Stopwatch.GetTimestamp() * 1000.0 / Stopwatch.Frequency;
            await pipe.WriteAsync(Encoding.UTF8.GetBytes($"{target}\n"));
            if (streaming)
            {
                await ReceiveStream(pipe,input,first,target,game,selected,complete);
                continue;
            }
            var batch = (await NextLine(input,8)).Split(' ');
            Require(Live(game) && batch.Length == 4 && batch[0] == (first ? "first" : "fresh") &&
                batch.Skip(1).All(x=>double.TryParse(x,out double ms) && double.IsFinite(ms) && ms > 0),
                "Invalid display batch");
            Console.WriteLine($"Viewer received {string.Join(" ",batch)} ms");
            await pipe.WriteAsync("received\n"u8.ToArray());
            Require(await NextLine(input,8) == (first ? "active" : "complete"),"Unexpected viewer state");
        }
        var result = NextLine(complete,18);
        while (!result.IsCompleted)
        {
            Require(Live(game) != streaming,"Unexpected renderer state while waiting for the peer");
            await Task.Delay(100);
        }
        Require(await result == "finished" && Live(game) != streaming,"Trial did not finish");
    }

    static async Task DesktopController(string name, string sid, int session, int target, long birth, bool service, int expected = 0, bool streaming = false)
    {
        using var self = Process.GetCurrentProcess();
        Require(Guid.TryParseExact(name,"N",out _) && session > 0 && target > 0 && birth > 0 &&
            (service ? self.SessionId == 0 && AppContext.BaseDirectory == GuestDir && expected > 0 : self.SessionId == session),
            "Invalid desktop comparison");
        Rights(self,service,"controller",!service);
        var acl = new PipeSecurity();
        acl.AddAccessRule(new PipeAccessRule(new SecurityIdentifier(sid),PipeAccessRights.ReadWrite,
            System.Security.AccessControl.AccessControlType.Allow));
        if (service)
            acl.AddAccessRule(new PipeAccessRule(new SecurityIdentifier("S-1-5-19"),PipeAccessRights.FullControl,
                System.Security.AccessControl.AccessControlType.Allow));
        using var game = service ? null : CheckGame(target,birth,sid,session,true);
        var run = ViewerTrial(name,"viewer-display",session,acl,target,birth,service,expected,streaming);
        if (!service && !run.IsCompleted)
        {
            int exit = await Task.Run(()=>Filtered($"{name} {self.Id} {target} {birth}{TimingArg}",streaming ? "display-stream-read" : "display-read"));
            await run;
            Require(exit == 0 && game != null && Live(game) != streaming,"Desktop comparison failed");
        }
        else await run;
    }
}

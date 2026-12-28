// Throwaway #224. Read only the selected game's identity. No process memory access.
using System;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Security.Principal;
using System.Text;
using Microsoft.Win32.SafeHandles;

static partial class Trial
{
    const string RallyImage = "Sol224Game.exe";
    static bool IsRally(string image) =>
        image.Equals(Path.Combine(AppContext.BaseDirectory,RallyImage),StringComparison.OrdinalIgnoreCase);

    [DllImport("kernel32.dll", SetLastError=true)]
    static extern SafeProcessHandle OpenProcess(uint rights, bool inherit, int pid);
    [DllImport("kernel32.dll", SetLastError=true)]
    static extern bool GetProcessTimes(SafeProcessHandle p, out long created, out long exited, out long kernel, out long user);
    [DllImport("kernel32.dll", CharSet=CharSet.Unicode, SetLastError=true)]
    static extern bool QueryFullProcessImageNameW(SafeProcessHandle p, uint flags, StringBuilder path, ref int size);

    static bool Live(SafeProcessHandle p) =>
        GetExitCodeProcess(p.DangerousGetHandle(), out int code) && code == 259;

    static SafeProcessHandle CheckGame(int pid, long birth, string sid, int session, bool standalone = false, bool quiet = false)
    {
        Require(pid > 0 && birth > 0, "Missing game identity");
        var p = OpenProcess(0x1000, false, pid); // PROCESS_QUERY_LIMITED_INFORMATION
        try
        {
            if (p.IsInvalid) throw new Win32Exception(Marshal.GetLastWin32Error(), "Game query denied");
            Require(GetProcessTimes(p, out long created, out _, out _, out _) && created == birth && Live(p),
                "Exited or reused game PID");
            var path = new StringBuilder(32768);
            int size = path.Capacity;
            Require(QueryFullProcessImageNameW(p, 0, path, ref size),"Unknown game image");
            if (standalone && IsRally(path.ToString()))
            {
                using var pin = PinBuild(RallyImage,AppContext.BaseDirectory);
                if (!quiet) Console.WriteLine("Verified standalone Rally build");
            }
            else Require(Path.GetFileName(path.ToString()).Equals(standalone ? "Sol224Window.exe" : "cod.exe",
                StringComparison.OrdinalIgnoreCase),"Unexpected game image");
            if (!OpenProcessToken(p, 8, out var token)) throw new Win32Exception(Marshal.GetLastWin32Error(), "Game token query denied");
            using (token)
            {
                var data = new byte[512];
                var buffer = GCHandle.Alloc(data, GCHandleType.Pinned);
                try
                {
                    Require(GetTokenInformation(token, 1, data, data.Length, out _), "Cannot establish game owner");
                    Require(new SecurityIdentifier(Marshal.ReadIntPtr(buffer.AddrOfPinnedObject())).Value == sid,
                        "Game owner mismatch");
                }
                finally { buffer.Free(); }
                Require(GetTokenInformation(token, 12, data, data.Length, out _) && BitConverter.ToInt32(data)==session,
                    "Game session mismatch");
            }
            Require(Live(p), "Game exited");
            if (!quiet) Console.WriteLine("Game verified by image, creation time, user and session");
            return p;
        }
        catch { p.Dispose(); throw; }
    }

    static int GameReference(int pid, long birth, bool standalone = false)
    {
        using var who = WindowsIdentity.GetCurrent();
        using var self = Process.GetCurrentProcess();
        Verify(self, Birth(self), "reference", true);
        using var game = CheckGame(pid,birth,who.User!.Value,self.SessionId,standalone);
        using var target = Process.GetProcessById(pid);
        using var output = new StreamWriter(Console.OpenStandardOutput()) { AutoFlush = true };
        Run(output,target,self,"fast").GetAwaiter().GetResult();
        Require(Live(game), "Game exited");
        return 0;
    }
}

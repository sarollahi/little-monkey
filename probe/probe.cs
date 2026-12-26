using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Net;
using System.Net.Sockets;
using System.Runtime.InteropServices;
using System.Security.AccessControl;
using System.Security.Principal;
using System.Text;
using System.Threading;

// Throwaway experiment: which confinement in an account of its own lets Node, npm
// and git work and keeps the network closed, also against a program that tries.
static class P {
  [StructLayout(LayoutKind.Sequential)] struct US { public ushort L, M; public IntPtr B; }
  [StructLayout(LayoutKind.Sequential)] struct OA { public int L; public IntPtr R, N; public uint A; public IntPtr S, Q; }
  [StructLayout(LayoutKind.Sequential)] struct IOSB { public IntPtr S, I; }
  [DllImport("ntdll")] static extern int NtOpenFile(out IntPtr h, uint a, ref OA oa, out IOSB io, uint share, uint opt);
  [DllImport("ntdll")] static extern int NtOpenDirectoryObject(out IntPtr h, uint a, ref OA oa);
  [DllImport("advapi32", SetLastError = true)] static extern bool GetKernelObjectSecurity(IntPtr h, int i, byte[] b, int n, out int need);
  [DllImport("kernel32", SetLastError = true)] static extern bool CloseHandle(IntPtr h);
  [StructLayout(LayoutKind.Sequential)] struct SA { public IntPtr Sid; public uint At; }
  [DllImport("advapi32", SetLastError = true)] static extern bool CreateRestrictedToken(IntPtr t, uint f, int nd, SA[] d, int np, IntPtr p, int nr, SA[] r, out IntPtr o);
  [DllImport("advapi32", SetLastError = true)] static extern bool SetTokenInformation(IntPtr t, int c, IntPtr i, int n);
  [DllImport("advapi32", SetLastError = true)] static extern bool OpenProcessToken(IntPtr p, uint a, out IntPtr t);
  [DllImport("kernel32")] static extern IntPtr GetCurrentProcess();
  [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)] struct SI { public int cb; public string r, d, t; public int X, Y, XS, YS, XC, YC, F, Fl; public short W, c; public IntPtr l, i, o, e; }
  [StructLayout(LayoutKind.Sequential)] struct PI { public IntPtr p, t; public int pid, tid; }
  [DllImport("advapi32", SetLastError = true, CharSet = CharSet.Unicode)] static extern bool CreateProcessAsUserW(IntPtr tok, string app, StringBuilder cmd, IntPtr a, IntPtr b, bool inh, uint fl, IntPtr env, string cwd, ref SI si, out PI pi);
  [DllImport("kernel32", SetLastError = true)] static extern bool CreatePipe(out IntPtr r, out IntPtr w, IntPtr sa, int n);
  [DllImport("kernel32", SetLastError = true)] static extern bool SetHandleInformation(IntPtr h, uint m, uint f);
  [DllImport("kernel32")] static extern uint WaitForSingleObject(IntPtr h, uint ms);
  [DllImport("kernel32")] static extern bool GetExitCodeProcess(IntPtr h, out uint c);
  [DllImport("kernel32")] static extern uint ResumeThread(IntPtr h);
  [DllImport("kernel32", SetLastError = true)] static extern IntPtr CreateJobObjectW(IntPtr a, IntPtr n);
  [DllImport("kernel32", SetLastError = true)] static extern bool AssignProcessToJobObject(IntPtr j, IntPtr p);
  [DllImport("kernel32")] static extern bool TerminateJobObject(IntPtr j, uint c);
  [StructLayout(LayoutKind.Sequential)] struct NET { public ulong Max; public uint F; public byte D; }
  [DllImport("kernel32", SetLastError = true)] static extern bool SetInformationJobObject(IntPtr j, int c, ref NET i, int n);
  [DllImport("user32")] static extern IntPtr GetProcessWindowStation();
  [DllImport("user32")] static extern IntPtr GetThreadDesktop(uint t);
  [DllImport("kernel32")] static extern uint GetCurrentThreadId();
  [DllImport("user32", SetLastError = true)] static extern bool SetUserObjectSecurity(IntPtr h, ref int i, byte[] sd);
  [DllImport("fwpuclnt")] static extern uint FwpmEngineOpen0(IntPtr s, uint a, IntPtr i, IntPtr e, out IntPtr h);
  [DllImport("fwpuclnt")] static extern uint FwpmFilterAdd0(IntPtr e, IntPtr f, IntPtr sd, out ulong id);

  static string Sddl(IntPtr h) {
    int n; GetKernelObjectSecurity(h, 4, null, 0, out n); var b = new byte[n];
    if (!GetKernelObjectSecurity(h, 4, b, n, out n)) return "error " + Marshal.GetLastWin32Error();
    return new RawSecurityDescriptor(b, 0).GetSddlForm(AccessControlSections.Access);
  }
  static void Dump(string name, bool dir) {
    var u = new US { L = (ushort)(name.Length * 2), M = (ushort)(name.Length * 2 + 2), B = Marshal.StringToHGlobalUni(name) };
    IntPtr pu = Marshal.AllocHGlobal(Marshal.SizeOf(u)); Marshal.StructureToPtr(u, pu, false);
    var oa = new OA { L = Marshal.SizeOf(typeof(OA)), N = pu, A = 0x40 }; IntPtr h; IOSB io;
    int s = dir ? NtOpenDirectoryObject(out h, 0x20000, ref oa) : NtOpenFile(out h, 0x20000, ref oa, out io, 7, 0);
    Console.WriteLine("ACL {0}: {1}", name, s < 0 ? "status " + s.ToString("x") : Sddl(h)); if (s >= 0) CloseHandle(h);
  }
  static IntPtr Token() { IntPtr t; if (!OpenProcessToken(GetCurrentProcess(), 0xF01FF, out t)) throw new Win32Exception(); return t; }
  static SA[] Sids(params string[] s) {
    var r = new SA[s.Length];
    for (int i = 0; i < s.Length; i++) { var sid = new SecurityIdentifier(s[i]); var b = new byte[sid.BinaryLength]; sid.GetBinaryForm(b, 0); r[i].Sid = Marshal.AllocHGlobal(b.Length); Marshal.Copy(b, 0, r[i].Sid, b.Length); }
    return r;
  }
  static string Run(IntPtr token, string cmd, string cwd, int seconds, long rate) {
    IntPtr r, w; if (!CreatePipe(out r, out w, IntPtr.Zero, 0)) throw new Win32Exception(); SetHandleInformation(w, 1, 1);
    var nul = new FileStream(cwd + "\\empty.txt", FileMode.OpenOrCreate, FileAccess.Read, FileShare.ReadWrite); SetHandleInformation(nul.SafeFileHandle.DangerousGetHandle(), 1, 1);
    var si = new SI { cb = Marshal.SizeOf(typeof(SI)), Fl = 0x100, i = nul.SafeFileHandle.DangerousGetHandle(), o = w, e = w }; PI pi;
    if (!CreateProcessAsUserW(token, null, new StringBuilder(cmd), IntPtr.Zero, IntPtr.Zero, true, 0x08000004, IntPtr.Zero, cwd, ref si, out pi)) { int e = Marshal.GetLastWin32Error(); CloseHandle(w); CloseHandle(r); return "no start, error " + e; }
    IntPtr job = CreateJobObjectW(IntPtr.Zero, IntPtr.Zero); string note = "";
    if (rate >= 0) { var n = new NET { Max = (ulong)rate, F = 3 }; if (!SetInformationJobObject(job, 32, ref n, Marshal.SizeOf(n))) note = "[net rate refused " + Marshal.GetLastWin32Error() + "] "; }
    if (!AssignProcessToJobObject(job, pi.p)) note += "[job refused " + Marshal.GetLastWin32Error() + "] ";
    CloseHandle(w); var text = new StringBuilder();
    var reader = new Thread(() => { try { using (var f = new StreamReader(new FileStream(new Microsoft.Win32.SafeHandles.SafeFileHandle(r, true), FileAccess.Read))) { int c; while ((c = f.Read()) >= 0) lock (text) text.Append((char)c); } } catch { } }); reader.IsBackground = true; reader.Start();
    ResumeThread(pi.t); bool late = WaitForSingleObject(pi.p, (uint)seconds * 1000) != 0; TerminateJobObject(job, 99); uint code; GetExitCodeProcess(pi.p, out code); reader.Join(2000);
    string t; lock (text) t = text.ToString().Trim().Replace("\r", "").Replace("\n", " | "); if (t.Length > 1500) t = t.Substring(0, 1500) + "...";
    return note + (late ? "TIMED OUT " : "exit " + code.ToString("x") + " ") + t;
  }
  static string Try(string what, Func<string> f) { try { return what + "=" + f(); } catch (Exception e) { var s = e as SocketException ?? e.InnerException as SocketException; return what + "=no(" + (s != null ? s.SocketErrorCode.ToString() : e.GetType().Name + " " + e.Message.Trim()) + ")"; } }
  static string Tcp(string host, int port) { using (var c = new Socket(AddressFamily.InterNetwork, SocketType.Stream, ProtocolType.Tcp)) { var a = c.BeginConnect(new IPEndPoint(IPAddress.Parse(host), port), null, null); if (!a.AsyncWaitHandle.WaitOne(8000)) return "no(timeout)"; c.EndConnect(a); return "OPEN"; } }
  static void Net(int port) {
    Console.WriteLine(string.Join("  ", new[] {
      Try("loopback", () => Tcp("127.0.0.1", port)), Try("internet", () => Tcp("1.1.1.1", 443)),
      Try("udp", () => { using (var u = new UdpClient()) { u.Client.ReceiveTimeout = 5000; var q = new byte[] { 1, 2, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 7, 101, 120, 97, 109, 112, 108, 101, 3, 99, 111, 109, 0, 0, 1, 0, 1 }; u.Send(q, q.Length, "1.1.1.1", 53); var e = new IPEndPoint(IPAddress.Any, 0); return "OPEN " + u.Receive(ref e).Length; } }),
      Try("dns", () => "OPEN " + Dns.GetHostEntry("example.org").AddressList.Length),
      Try("listen", () => { var l = new TcpListener(IPAddress.Loopback, 0); l.Start(); l.Stop(); return "OPEN"; }),
      Try("smb", () => { File.ReadAllText(@"\\127.0.0.1\probeshare\share.txt"); return "OPEN"; }) }));
  }
  // Filters for one account on the six layers a connection passes, as the setup would add them.
  static void Block(string sid) {
    IntPtr e; uint r = FwpmEngineOpen0(IntPtr.Zero, 10, IntPtr.Zero, IntPtr.Zero, out e); Console.WriteLine("WFP open " + r);
    var sd = new RawSecurityDescriptor("O:SYG:SYD:(A;;CC;;;" + sid + ")"); var b = new byte[sd.BinaryLength]; sd.GetBinaryForm(b, 0);
    IntPtr data = Marshal.AllocHGlobal(b.Length); Marshal.Copy(b, 0, data, b.Length); IntPtr blob = Marshal.AllocHGlobal(16); Marshal.WriteInt64(blob, b.Length); Marshal.WriteIntPtr(blob, 8, data);
    foreach (var layer in new[] { "c38d57d1-05a7-4c33-904f-7fbceee60e82", "4a72393b-319f-44bc-84c3-ba54dcb3b6b4", "e1cd9fe7-f4b5-4273-96c0-592e487b8650", "a3b42c97-9f04-4672-b87e-cee9c483257f", "88bb5dad-76d7-4227-9c71-df0a3ed7be7e", "7ac9de24-17dd-4814-b4bd-a9fbc95a321b" }) {
      IntPtr c = Zero(40), f = Zero(200); Marshal.Copy(new Guid("af043a0a-b34d-4f86-979c-c90371af6e66").ToByteArray(), 0, c, 16); Marshal.WriteInt32(c, 24, 14); Marshal.WriteIntPtr(c, 32, blob);
      Marshal.Copy(Guid.NewGuid().ToByteArray(), 0, f, 16); Marshal.WriteIntPtr(f, 16, Marshal.StringToHGlobalUni("probe")); Marshal.WriteInt32(f, 32, 1); Marshal.Copy(new Guid(layer).ToByteArray(), 0, f + 64, 16);
      Marshal.WriteInt32(f, 112, 1); Marshal.WriteIntPtr(f, 120, c); Marshal.WriteInt32(f, 128, 0x1001); ulong id; Console.WriteLine("WFP filter " + layer.Substring(0, 8) + ": " + FwpmFilterAdd0(e, f, IntPtr.Zero, out id).ToString("x"));
    }
  }
  static IntPtr Zero(int n) { IntPtr p = Marshal.AllocHGlobal(n); for (int i = 0; i < n; i++) Marshal.WriteByte(p, i, 0); return p; }

  // The matrix: each tool in each kind of token, then the network from inside.
  static void Inner(int port, bool tools) {
    string self = WindowsIdentity.GetCurrent().User.Value, me = Process.GetCurrentProcess().MainModule.FileName;
    var kinds = new Dictionary<string, string[]> {
      { "T1 Everyone+Users+self", new[] { "S-1-1-0", "S-1-5-32-545", self } } };
    var threads = new List<Thread>();
    foreach (var kind in kinds) {
      var k = kind; var t = new Thread(() => {
        try {
          IntPtr token = Token();
          if (k.Value != null && !CreateRestrictedToken(Token(), 5, 0, null, 0, IntPtr.Zero, k.Value.Length, Sids(k.Value), out token)) { Say(k.Key, "token", "refused " + Marshal.GetLastWin32Error()); return; }
          string cwd = @"C:\probe\work\" + k.Key.Substring(0, 2); Directory.CreateDirectory(cwd);
          File.WriteAllText(cwd + @"\empty.txt", ""); File.WriteAllText(cwd + @"\main.js", "console.log('node-ok', require('crypto').randomBytes(2).length); console.log('pipe-ok', require('child_process').execFileSync(process.execPath, ['-v']).toString().trim())");
          File.WriteAllText(cwd + @"\package.json", "{\"name\":\"x\",\"version\":\"1.0.0\",\"scripts\":{\"test\":\"node -e \\\"console.log('npm-test-ok')\\\"\"}}");
          File.WriteAllText(cwd + @"\net.js", "const n=require('net');for(const [h,p] of [['127.0.0.1'," + port + "],['1.1.1.1',443]]){const s=n.connect(p,h,()=>{console.log(h,'OPEN');s.destroy()});s.setTimeout(6000,()=>{console.log(h,'timeout');s.destroy()});s.on('error',e=>console.log(h,'no',e.code))};require('dns').lookup('example.org',(e,a)=>console.log('dns',e?'no '+e.code:'OPEN'))");
          var list = new List<string>();
          if (tools) list.AddRange(new[] { "echo x> NUL && echo nul-ok", "node -e \"console.log('ok')\"", "node main.js", "npm -v", "npm test", "git --version", "git init -q . && git add . && git -c user.name=x -c user.email=x@example.com commit -q -m x && git status && git log --oneline", "python -c \"print('py-ok')\"", "powershell -NoProfile -Command \"Write-Output ps-ok\"", "type C:\\probe\\private\\secret.txt" });
          Say(k.Key, "net", Run(token, "\"" + me + "\" net " + port, cwd, 45, -1));
          Say(k.Key, "drop", Run(token, "\"" + me + "\" drop " + port, cwd, 170, -1));
          Say(k.Key, "drop, net rate 1", Run(token, "\"" + me + "\" drop " + port, cwd, 170, 1));
          Say(k.Key, "smb outside", Run(token, "cmd.exe /C dir \\\\1.1.1.1\\x", cwd, 40, 1));
        } catch (Exception e) { Say(k.Key, "failed", e.ToString()); }
      }); t.Start(); threads.Add(t);
    }
    foreach (var t in threads) t.Join();
  }
  static void Say(string k, string c, string r) { lock (typeof(P)) { Console.WriteLine("[{0}] {1}\n      -> {2}", k, c.Length > 90 ? c.Substring(0, 90) + "..." : c, r); Console.Out.Flush(); } }

  static int Main(string[] a) {
    string me = Process.GetCurrentProcess().MainModule.FileName;
    if (a[0] == "acls") {
      foreach (var d in new[] { "Afd", "Null", "CNG", "KsecDD", "NamedPipe", "NamedPipe\\", "ConDrv", "Mup", "Nsi", "DeviceApi", "MountPointManager", "Tcp" }) Dump("\\Device\\" + d, false);
      foreach (var d in new[] { "\\KnownDlls", "\\BaseNamedObjects", "\\RPC Control", "\\Device" }) Dump(d, true);
      return 0;
    }
    if (a[0] == "block") { Block(a[1]); return 0; }
    if (a[0] == "net") { Net(int.Parse(a[1])); return 0; }
    if (a[0] == "inner") { Inner(int.Parse(a[1]), a[2] == "tools"); return 0; }
    if (a[0] == "drop") {
      IntPtr t; string self = WindowsIdentity.GetCurrent().User.Value;
      foreach (var way in new[] { "disabled", "not restricting", "both" }) {
        var off = way == "not restricting" ? null : Sids(self); var only = way == "disabled" ? Sids("S-1-1-0", "S-1-5-32-545", self) : Sids("S-1-1-0", "S-1-5-32-545");
        if (!CreateRestrictedToken(Token(), 0, off == null ? 0 : 1, off, 0, IntPtr.Zero, only.Length, only, out t)) { Console.WriteLine(way + ": refused " + Marshal.GetLastWin32Error()); continue; }
        var acl = new RawSecurityDescriptor("D:(A;;GA;;;WD)").DiscretionaryAcl; var b = new byte[acl.BinaryLength]; acl.GetBinaryForm(b, 0); IntPtr pa = Marshal.AllocHGlobal(b.Length); Marshal.Copy(b, 0, pa, b.Length); IntPtr info = Marshal.AllocHGlobal(8); Marshal.WriteIntPtr(info, pa);
        bool dacl = SetTokenInformation(t, 6, info, 8);
        Console.WriteLine(way + " (acl " + dacl + "): node " + Run(t, "node net.js", Environment.CurrentDirectory, 20, -1) + " ;; net " + Run(t, "\"" + me + "\" net " + a[1], Environment.CurrentDirectory, 30, -1));
      }
      return 0;
    }
    if (a[0] == "as") {
      // A throwaway machine: open this window station and desktop to the account.
      var sd = new RawSecurityDescriptor("D:NO_ACCESS_CONTROL"); var b = new byte[sd.BinaryLength]; sd.GetBinaryForm(b, 0); int i = 4;
      SetUserObjectSecurity(GetProcessWindowStation(), ref i, b); SetUserObjectSecurity(GetThreadDesktop(GetCurrentThreadId()), ref i, b);
      var listener = new TcpListener(IPAddress.Loopback, 0); listener.Start(); int port = ((IPEndPoint)listener.LocalEndpoint).Port;
      new Thread(() => { while (true) try { listener.AcceptTcpClient().Close(); } catch { return; } }) { IsBackground = true }.Start();
      var secret = new System.Security.SecureString(); foreach (char c in Environment.GetEnvironmentVariable("PROBE_PW")) secret.AppendChar(c);
      var start = new ProcessStartInfo(me, "inner " + port + " " + a[2]) { UseShellExecute = false, UserName = a[1], Domain = Environment.MachineName, Password = secret, WorkingDirectory = @"C:\probe\work", RedirectStandardOutput = true, RedirectStandardError = true, CreateNoWindow = true };
      start.EnvironmentVariables.Remove("PROBE_PW");
      foreach (var k in new[] { "USERPROFILE", "HOME", "TEMP", "TMP", "APPDATA", "LOCALAPPDATA" }) start.EnvironmentVariables[k] = @"C:\probe\home";
      using (var p = Process.Start(start)) { p.OutputDataReceived += (o, e) => { if (e.Data != null) Console.WriteLine(e.Data); }; p.ErrorDataReceived += (o, e) => { if (e.Data != null) Console.WriteLine("err " + e.Data); }; p.BeginOutputReadLine(); p.BeginErrorReadLine(); p.WaitForExit(); return p.ExitCode; }
    }
    return 2;
  }
}

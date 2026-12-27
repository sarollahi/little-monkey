using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Security.AccessControl;
using System.Security.Principal;
using System.Text;
using System.Threading;

// Throwaway experiment: can Node, npm and git work inside an AppContainer without
// network, when the program gets device names of its own?
static class C {
  [StructLayout(LayoutKind.Sequential)] struct US { public ushort L, M; public IntPtr B; }
  [StructLayout(LayoutKind.Sequential)] struct OA { public int L; public IntPtr R, N; public uint A; public IntPtr S, Q; }
  [DllImport("ntdll")] static extern int NtCreateDirectoryObject(out IntPtr h, uint a, ref OA oa);
  [DllImport("ntdll")] static extern int NtCreateSymbolicLinkObject(out IntPtr h, uint a, ref OA oa, ref US target);
  [DllImport("ntdll")] static extern int NtCreateLowBoxToken(out IntPtr token, IntPtr existing, uint access, ref OA oa, IntPtr sid, int count, IntPtr caps, int handles, IntPtr list);
  [DllImport("advapi32", SetLastError = true)] static extern bool OpenProcessToken(IntPtr p, uint a, out IntPtr t);
  [DllImport("kernel32")] static extern IntPtr GetCurrentProcess();
  [DllImport("advapi32", SetLastError = true, CharSet = CharSet.Unicode)] static extern bool CreateProcessAsUserW(IntPtr t, string app, StringBuilder cmd, IntPtr a, IntPtr b, bool inh, uint fl, IntPtr env, string cwd, ref SI si, out PI pi);
  static bool LowBox = false; static bool OptOut = false;
  static IntPtr Token(IntPtr sid, IntPtr caps, int n) { IntPtr own, t; if (!OpenProcessToken(GetCurrentProcess(), 0xF01FF, out own)) throw new Win32Exception(); var oa = new OA { L = Marshal.SizeOf(typeof(OA)) }; int s = NtCreateLowBoxToken(out t, own, 0xF01FF, ref oa, sid, n, caps, 0, IntPtr.Zero); if (s < 0) throw new Exception("lowbox " + s.ToString("x")); return t; }
  [DllImport("kernel32", SetLastError = true, CharSet = CharSet.Unicode)] static extern IntPtr CreateNamedPipeW(string n, uint open, uint mode, uint max, uint o, uint i, uint t, IntPtr sa);
  [DllImport("kernel32", SetLastError = true)] static extern bool WaitForDebugEvent(byte[] e, uint ms);
  [DllImport("kernel32", SetLastError = true)] static extern bool ContinueDebugEvent(uint p, uint t, uint s);
  [DllImport("advapi32", SetLastError = true)] static extern bool GetTokenInformation(IntPtr t, int c, byte[] b, int n, out int len);
  [DllImport("advapi32", SetLastError = true, CharSet = CharSet.Unicode)] static extern bool CreateProcessWithLogonW(string u, string d, string p, uint f, string app, StringBuilder cmd, uint fl, IntPtr env, string cwd, ref SI si, out PI pi);
  static bool Follow = false; static IntPtr Existing = IntPtr.Zero;
  // Every program of the tree stops before its first instruction and gets the device list.
  static string FollowTree(PI pi, IntPtr devices, int seconds, IntPtr job) {
    var e = new byte[256]; var clock = Stopwatch.StartNew(); int programs = 0, refused = 0, open = 0; bool late = false, ended = false;
    while (true) {
      if (!WaitForDebugEvent(e, 200)) { if (ended || clock.ElapsedMilliseconds > (seconds + 3) * 1000) break; if (!ended && clock.ElapsedMilliseconds > seconds * 1000) { late = true; TerminateJobObject(job, 99); } continue; }
      uint code = BitConverter.ToUInt32(e, 0), pid = BitConverter.ToUInt32(e, 4), tid = BitConverter.ToUInt32(e, 8), status = 0x00010002;
      if (code == 3) { programs++; open++; IntPtr p = (IntPtr)BitConverter.ToInt64(e, 24); if (NtSetInformationProcess(p, 23, ref devices, 8) < 0) refused++; CloseHandle((IntPtr)BitConverter.ToInt64(e, 16)); }
      if (code == 6) CloseHandle((IntPtr)BitConverter.ToInt64(e, 16));
      if (code == 1) { uint x = BitConverter.ToUInt32(e, 16); if (x != 0x80000003 && x != 0x4000001F) status = 0x80010001; }
      if (code == 5) { open--; if (pid == pi.pid) { ended = true; } }
      ContinueDebugEvent(pid, tid, status); if (ended && open <= 0) break; if (ended) TerminateJobObject(job, 99);
      if (!late && clock.ElapsedMilliseconds > seconds * 1000) { late = true; TerminateJobObject(job, 99); }
    }
    return "{" + programs + " programs" + (refused > 0 ? ", " + refused + " REFUSED" : "") + "} ";
  }
  [DllImport("ntdll")] static extern int NtQueryDirectoryObject(IntPtr h, IntPtr b, int n, bool one, bool restart, ref uint c, out uint len);
  [DllImport("kernel32", SetLastError = true)] static extern bool WriteFile(IntPtr h, byte[] b, int n, out int w, IntPtr o);
  [DllImport("kernel32", SetLastError = true)] static extern bool ReadFile(IntPtr h, byte[] b, int n, out int w, IntPtr o);
  [DllImport("ntdll")] static extern int NtOpenDirectoryObject(out IntPtr h, uint a, ref OA oa);
  [DllImport("ntdll")] static extern int NtQuerySecurityObject(IntPtr h, uint i, byte[] sd, int n, out int needed);
  [DllImport("ntdll")] static extern int NtSetSecurityObject(IntPtr h, uint i, byte[] sd);
  [DllImport("ntdll")] static extern int NtSetInformationProcess(IntPtr p, int c, ref IntPtr i, int n);
  [DllImport("userenv", CharSet = CharSet.Unicode)] static extern int CreateAppContainerProfile(string n, string d, string e, IntPtr c, int k, out IntPtr sid);
  [DllImport("userenv", CharSet = CharSet.Unicode)] static extern int DeriveAppContainerSidFromAppContainerName(string n, out IntPtr sid);
  [DllImport("kernel32", SetLastError = true)] static extern bool InitializeProcThreadAttributeList(IntPtr l, int n, int f, ref IntPtr size);
  [DllImport("kernel32", SetLastError = true)] static extern bool UpdateProcThreadAttribute(IntPtr l, uint f, IntPtr a, IntPtr v, IntPtr s, IntPtr p, IntPtr r);
  [StructLayout(LayoutKind.Sequential)] struct SA { public int n; public IntPtr sd; public int inherit; }
  [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)] struct SI { public int cb; public string r, d, t; public int X, Y, XS, YS, XC, YC, F, Fl; public short W, c; public IntPtr l, i, o, e, attributes; }
  [StructLayout(LayoutKind.Sequential)] struct PI { public IntPtr p, t; public int pid, tid; }
  [DllImport("kernel32", SetLastError = true, CharSet = CharSet.Unicode)] static extern bool CreateProcessW(string app, StringBuilder cmd, IntPtr a, IntPtr b, bool inh, uint fl, IntPtr env, string cwd, ref SI si, out PI pi);
  [DllImport("kernel32", SetLastError = true)] static extern bool CreatePipe(out IntPtr r, out IntPtr w, IntPtr sa, int n);
  [DllImport("kernel32", SetLastError = true)] static extern bool SetHandleInformation(IntPtr h, uint m, uint f);
  [DllImport("kernel32", SetLastError = true, CharSet = CharSet.Unicode)] static extern IntPtr CreateFileW(string n, uint a, uint s, ref SA sa, uint c, uint f, IntPtr t);
  [DllImport("kernel32")] static extern uint WaitForSingleObject(IntPtr h, uint ms);
  [DllImport("kernel32")] static extern bool GetExitCodeProcess(IntPtr h, out uint c);
  [DllImport("kernel32")] static extern uint ResumeThread(IntPtr h);
  [DllImport("kernel32")] static extern bool CloseHandle(IntPtr h);
  [DllImport("kernel32", SetLastError = true)] static extern IntPtr CreateJobObjectW(IntPtr a, IntPtr n);
  [DllImport("kernel32", SetLastError = true)] static extern bool AssignProcessToJobObject(IntPtr j, IntPtr p);
  [DllImport("kernel32")] static extern bool TerminateJobObject(IntPtr j, uint c);

  static IntPtr Open(string name, uint access) {
    if (!name.StartsWith("\\\\")) { IntPtr d; var u = Text(name); var oa = new OA { L = Marshal.SizeOf(typeof(OA)), A = 0x40, N = Marshal.AllocHGlobal(16) }; Marshal.StructureToPtr(u, oa.N, false); int s = NtOpenDirectoryObject(out d, access, ref oa); if (s < 0) throw new Exception("open " + s.ToString("x")); return d; }
    var sa = new SA { n = Marshal.SizeOf(typeof(SA)) }; IntPtr h = CreateFileW(name, access, 7, ref sa, 3, 0x02000000, IntPtr.Zero); if (h == (IntPtr)(-1)) throw new Win32Exception(); return h;
  }
  static RawSecurityDescriptor Security(IntPtr h) { int n; var b = new byte[65536]; int s = -1; foreach (uint what in new uint[] { 0x17, 7, 4, 1 }) { s = NtQuerySecurityObject(h, what, b, b.Length, out n); if (s >= 0) break; } if (s < 0) throw new Exception("query " + s.ToString("x")); return new RawSecurityDescriptor(b, 0); }
  static void Show(string name) { try { Console.WriteLine("SD " + name + " = " + Security(Open(name, 0x20000)).GetSddlForm(AccessControlSections.All)); } catch (Exception e) { Console.WriteLine("SD " + name + ": " + e.Message); } }
  static void Grant(string name, string sid, int mask) {
    try { IntPtr h = Open(name, 0x60000); var sd = Security(h); sd.DiscretionaryAcl.InsertAce(sd.DiscretionaryAcl.Count, new CommonAce(AceFlags.None, AceQualifier.AccessAllowed, mask, new SecurityIdentifier(sid), false, null)); var b = new byte[sd.BinaryLength]; sd.GetBinaryForm(b, 0); int s = NtSetSecurityObject(h, 4, b); Console.WriteLine("grant " + name + " " + s.ToString("x")); CloseHandle(h); Show(name); } catch (Exception e) { Console.WriteLine("grant " + name + ": " + e.Message); }
  }
  static IntPtr[] Caps = new IntPtr[0];
  static IntPtr Keep(byte[] b) { IntPtr p = Marshal.AllocHGlobal(b.Length); Marshal.Copy(b, 0, p, b.Length); return p; }
  static US Text(string s) { return new US { L = (ushort)(s.Length * 2), M = (ushort)(s.Length * 2 + 2), B = Marshal.StringToHGlobalUni(s) }; }
  static OA Object(IntPtr root, string name, string sddl) {
    var sd = new RawSecurityDescriptor(sddl); var b = new byte[sd.BinaryLength]; sd.GetBinaryForm(b, 0); var oa = new OA { L = Marshal.SizeOf(typeof(OA)), R = root, A = 0x40, S = Keep(b) };
    if (name != null) { var u = Text(name); oa.N = Marshal.AllocHGlobal(Marshal.SizeOf(u)); Marshal.StructureToPtr(u, oa.N, false); } return oa;
  }
  // Device names of its own: what is not in here is looked up in the system's list.
  static IntPtr Devices(string container, params string[] pairs) {
    string sddl = "D:(A;;GA;;;" + WindowsIdentity.GetCurrent().User.Value + ")(A;;GR;;;" + container + ")(A;;0x3;;;" + container + ")"; IntPtr dir; var oa = Object(IntPtr.Zero, null, sddl);
    int s = 0; if (Existing != IntPtr.Zero) dir = Existing; else s = NtCreateDirectoryObject(out dir, 0xF000F, ref oa); if (s < 0) throw new Exception("directory " + s.ToString("x"));
    var folders = new Dictionary<string, IntPtr>(); Keepers.Add(dir);
    for (int i = 0; i < pairs.Length; i += 2) { IntPtr link, at = dir; string so = ""; var parts = pairs[i].Split('\\');
      for (int k = 0; k + 1 < parts.Length; k++) { so += "\\" + parts[k]; IntPtr inner; if (!folders.TryGetValue(so, out inner)) { oa = Object(at, parts[k], sddl); s = NtCreateDirectoryObject(out inner, 0xF000F, ref oa); if (s < 0) throw new Exception("folder " + s.ToString("x")); folders[so] = inner; } at = inner; }
      oa = Object(at, parts[parts.Length - 1], sddl.Replace("0x3", "0x1")); var t = Text(pairs[i + 1]); s = NtCreateSymbolicLinkObject(out link, 0xF0001, ref oa, ref t); if (s < 0) throw new Exception("link " + s.ToString("x")); }
    return dir;
  }
  static string Run(IntPtr sid, IntPtr devices, string command, string cwd, int seconds) {
    IntPtr r, w; if (!CreatePipe(out r, out w, IntPtr.Zero, 0)) throw new Win32Exception(); SetHandleInformation(w, 1, 1);
    var sa = new SA { n = Marshal.SizeOf(typeof(SA)), inherit = 1 }; IntPtr nul = CreateFileW("NUL", 0x80000000, 3, ref sa, 3, 0, IntPtr.Zero);
    IntPtr size = IntPtr.Zero; InitializeProcThreadAttributeList(IntPtr.Zero, 2, 0, ref size); IntPtr list = Marshal.AllocHGlobal(size); InitializeProcThreadAttributeList(list, 2, 0, ref size);
    IntPtr caps = Marshal.AllocHGlobal(24); Marshal.WriteIntPtr(caps, sid); IntPtr each = Marshal.AllocHGlobal(16 * Math.Max(1, Caps.Length)); for (int i = 0; i < Caps.Length; i++) { Marshal.WriteIntPtr(each, i * 16, Caps[i]); Marshal.WriteInt64(each, i * 16 + 8, 4); }
    Marshal.WriteIntPtr(caps, 8, Caps.Length == 0 ? IntPtr.Zero : each); Marshal.WriteInt64(caps, 16, Caps.Length);
    if (OptOut) { IntPtr one = Marshal.AllocHGlobal(4); Marshal.WriteInt32(one, 1); if (!UpdateProcThreadAttribute(list, 0, (IntPtr)0x2000F, one, (IntPtr)4, IntPtr.Zero, IntPtr.Zero)) throw new Win32Exception(); }
    if (sid != IntPtr.Zero && !LowBox && !UpdateProcThreadAttribute(list, 0, (IntPtr)0x20009, caps, (IntPtr)24, IntPtr.Zero, IntPtr.Zero)) throw new Win32Exception();
    var si = new SI { cb = Marshal.SizeOf(typeof(SI)), Fl = 0x100, i = nul, o = w, e = w, attributes = sid == IntPtr.Zero || LowBox ? IntPtr.Zero : list }; PI pi;
    var env = new SortedDictionary<string, string>(StringComparer.OrdinalIgnoreCase); foreach (var k in new[] { "PATH", "PATHEXT", "SystemRoot", "SystemDrive", "ComSpec", "windir", "NUMBER_OF_PROCESSORS", "PROCESSOR_ARCHITECTURE", "OS" }) env[k] = Environment.GetEnvironmentVariable(k);
    if (Path != null) env["PATH"] = Path;
    string home = cwd + "\\.home"; Directory.CreateDirectory(home); foreach (var k in new[] { "HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "TEMP", "TMP" }) env[k] = home; env["NO_COLOR"] = "1"; env["CI"] = "1"; env["npm_config_update_notifier"] = "false";
    var block = new StringBuilder(); foreach (var p in env) block.Append(p.Key + "=" + p.Value + "\0"); block.Append("\0");
    bool started = LowBox ? CreateProcessAsUserW(Token(sid, Caps.Length == 0 ? IntPtr.Zero : each, Caps.Length), null, new StringBuilder("cmd.exe /D /S /C \"set \"TMP=" + home + "\"&set \"TEMP=" + home + "\"&" + command + "\""), IntPtr.Zero, IntPtr.Zero, true, 0x08080404 | (Follow ? 1u : 0u), Marshal.StringToHGlobalUni(block.ToString()), cwd, ref si, out pi) : CreateProcessW(null, new StringBuilder("cmd.exe /D /S /C \"set \"TMP=" + home + "\"&set \"TEMP=" + home + "\"&" + command + "\""), IntPtr.Zero, IntPtr.Zero, true, 0x08080404 | (Follow ? 1u : 0u), Marshal.StringToHGlobalUni(block.ToString()), cwd, ref si, out pi);
    if (!started) { int e = Marshal.GetLastWin32Error(); CloseHandle(w); CloseHandle(r); return "no start, error " + e; }
    CloseHandle(w); CloseHandle(nul); string note = "";
    if (devices != IntPtr.Zero) { int s = NtSetInformationProcess(pi.p, 23, ref devices, 8); if (s < 0) note = "[devices refused " + s.ToString("x") + "] "; }
    IntPtr job = CreateJobObjectW(IntPtr.Zero, IntPtr.Zero); AssignProcessToJobObject(job, pi.p); var text = new StringBuilder();
    var reader = new Thread(() => { try { using (var f = new StreamReader(new FileStream(new Microsoft.Win32.SafeHandles.SafeFileHandle(r, true), FileAccess.Read))) { int c; while ((c = f.Read()) >= 0) lock (text) text.Append((char)c); } } catch { } }); reader.Start();
    ResumeThread(pi.t); if (Follow) note += FollowTree(pi, devices, seconds, job); bool late = WaitForSingleObject(pi.p, (uint)seconds * 1000) != 0; TerminateJobObject(job, 99); uint code; GetExitCodeProcess(pi.p, out code); reader.Join(2000);
    string t; lock (text) t = text.ToString().Trim().Replace("\r", "").Replace("\n", " | "); if (t.Length > 3500) t = t.Substring(0, 3000) + " ... " + t.Substring(t.Length - 450);
    return note + (late ? "TIMED OUT " : "exit " + code.ToString("x") + " ") + t;
  }
  static List<IntPtr> Keepers = new List<IntPtr>();
  static IntPtr Map = IntPtr.Zero; static string Path = null;
  static string Try(IntPtr sid, string line, string cwd) { try { return Run(sid, Map, line, cwd, 12); } catch (Exception e) { return "FAILED " + e.Message; } }
  static int Main(string[] a) {
    IntPtr sid; int hr = CreateAppContainerProfile("lm.probe", "lm.probe", "lm.probe", IntPtr.Zero, 0, out sid); if (hr != 0) DeriveAppContainerSidFromAppContainerName("lm.probe", out sid);
    string text = new SecurityIdentifier(sid).Value; if (a[0] == "sid") { Console.WriteLine(text); return 0; }
    if (a[0] == "show") { for (int i = 1; i < a.Length; i++) Show(a[i]); return 0; }
    if (a[0] == "grant") { Grant(a[1], text, Convert.ToInt32(a[2], 16)); return 0; }
    if (a[0] == "devices") {
      var names = new List<string>(); foreach (var place in new[] { @"\Device", @"\GLOBAL??" }) {
        IntPtr d = Open(place, 1), b = Marshal.AllocHGlobal(4096); uint c = 0, n; while (NtQueryDirectoryObject(d, b, 4096, true, false, ref c, out n) == 0) { var u = (US)Marshal.PtrToStructure(b, typeof(US)); string name = Marshal.PtrToStringUni(u.B, u.L / 2); names.Add((place == @"\Device" ? @"\\.\GLOBALROOT\Device\" : @"\\.\") + name); }
      }
      File.WriteAllLines(a[1], names.ToArray()); Console.WriteLine(names.Count + " device names"); return 0;
    }
    if (a[0] == "session") {
      // The same user in a sign-in session of its own: what CreateProcessWithLogonW calls network credentials only.
      var line = new StringBuilder("\"" + Process.GetCurrentProcess().MainModule.FileName + "\" helper"); for (int i = 1; i < a.Length; i++) line.Append(" \"" + a[i] + "\"");
      var si = new SI { cb = Marshal.SizeOf(typeof(SI)) - 8 }; PI pi; if (!CreateProcessWithLogonW("lm", ".", "lm", 2, null, line, 0x08000000, IntPtr.Zero, a[3], ref si, out pi)) { Console.WriteLine("no session, error " + Marshal.GetLastWin32Error()); return 0; }
      WaitForSingleObject(pi.p, 170000); Console.WriteLine(File.Exists(a[3] + "\\helper.log") ? File.ReadAllText(a[3] + "\\helper.log") : "nothing written"); return 0;
    }
    if (a[0] == "helper") {
      var log = new StreamWriter(a[3] + "\\helper.log"); log.AutoFlush = true; Console.SetOut(log);
      try {
        IntPtr own; OpenProcessToken(GetCurrentProcess(), 8, out own); var st = new byte[64]; int n; GetTokenInformation(own, 10, st, 64, out n); string place = @"\Sessions\0\DosDevices\" + BitConverter.ToUInt32(st, 12).ToString("x8") + "-" + BitConverter.ToUInt32(st, 8).ToString("x8");
        File.Exists(@"C:\Windows"); Console.WriteLine("session " + place); IntPtr dir = Open(place, 0x6000F); var sd = Security(dir); Console.WriteLine("SD " + sd.GetSddlForm(AccessControlSections.All));
        sd.DiscretionaryAcl.InsertAce(sd.DiscretionaryAcl.Count, new CommonAce(AceFlags.None, AceQualifier.AccessAllowed, 3, new SecurityIdentifier(sid), false, null)); var b = new byte[sd.BinaryLength]; sd.GetBinaryForm(b, 0); Console.WriteLine("let the container in: " + NtSetSecurityObject(dir, 4, b).ToString("x")); Existing = dir;
      } catch (Exception e) { Console.WriteLine("FAILED " + e.Message); }
      var rest = new string[a.Length - 1]; Array.Copy(a, 1, rest, 0, rest.Length); a = rest;
    }
    if (a[0] == "pipes") {
      string own = @"Sessions\" + Process.GetCurrentProcess().SessionId + @"\AppContainerNamedObjects\" + text + @"\";
      foreach (var name in new[] { @"\\.\pipe\lm1", @"\\?\pipe\uv\lm1", @"\\.\pipe\LOCAL\lm1", @"\\?\pipe\LOCAL\lm1", @"\\?\pipe\LOCAL\uv\lm1", @"\\.\pipe\" + own + "lm1", @"\\.\GLOBALROOT\Device\NamedPipe\LOCAL\lm1", @"\\.\LP\lm1", @"\\.\LQ\lm1", @"\\.\LR\lm1", @"\\.\LS\lm1" })
        foreach (uint flags in new uint[] { 0x40080003, 0x400C0003 }) {
          IntPtr h = CreateNamedPipeW(name, flags, 0, 1, 65536, 65536, 0, IntPtr.Zero); int e = Marshal.GetLastWin32Error(); string client = "";
          if (h != (IntPtr)(-1)) { var sa = new SA { n = Marshal.SizeOf(typeof(SA)) }; IntPtr k = CreateFileW(name, 0xC0000000, 0, ref sa, 3, 0, IntPtr.Zero); client = k == (IntPtr)(-1) ? ", client error " + Marshal.GetLastWin32Error() : ", client ok"; if (k != (IntPtr)(-1)) CloseHandle(k); CloseHandle(h); }
          Console.Write(name + " " + flags.ToString("x") + ": " + (h == (IntPtr)(-1) ? "error " + e : "ok" + client) + "; ");
        }
      return 0;
    }
    if (a[0] == "scan") {
      foreach (var name in File.ReadAllLines(a[1])) {
        string said = null; var t = new Thread(() => { var sa = new SA { n = Marshal.SizeOf(typeof(SA)) }; IntPtr h = CreateFileW(name, 0xC0000000, 7, ref sa, 3, 0, IntPtr.Zero); if (h == (IntPtr)(-1)) return; int w = -1, g = -1; bool wrote = WriteFile(h, new byte[5], 5, out w, IntPtr.Zero); int we = Marshal.GetLastWin32Error(); said = "opened, write " + (wrote ? "ok " + w : "error " + we); bool got = ReadFile(h, new byte[5], 5, out g, IntPtr.Zero); int re = Marshal.GetLastWin32Error(); said += ", read " + (got ? "ok " + g : "error " + re); }); t.IsBackground = true; t.Start(); t.Join(700);
        if (said != null) Console.WriteLine(name + ": " + said);
      }
      Console.WriteLine("scan done"); Console.Out.Flush(); Environment.Exit(0);
    }
    if (a[0] == "map-inside") {
      IntPtr d = Devices(text, "ZZZ", @"\??\" + a[1], "NUL", @"\??\" + a[1] + @"\nul.txt", "PIPE", @"\Device\NamedPipe\LOCAL");
      foreach (var low in new[] { false, true }) { LowBox = low; foreach (var c in new[] { @"type \\.\ZZZ\main.js", @"echo into-a-file> NUL && echo nul-ok", "node -e \"require('net').createServer().listen('\\\\\\\\.\\\\pipe\\\\lm1',()=>{console.log('pipe-ok');process.exit()}).on('error',e=>console.log(e.code))\"" }) Console.WriteLine("[map inside, lowbox {2}] {0}\n      -> {1}", c, Run(sid, d, c, a[1], 20), low); }
      return 0;
    }
    if (a[0] == "map") {
      IntPtr d = Devices(text, "ZZZ", @"\??\C:\Windows", "NUL", @"\??\C:\probe\bin\nul.txt");
      foreach (var c in new[] { @"dir /b \\.\ZZZ\System32\ntdll.dll", @"echo into-a-file> NUL", @"dir /b \\.\ZZZ\System32\kernel32.dll" }) Console.WriteLine("[map, no container] {0}\n      -> {1}", c, Run(IntPtr.Zero, d, c, a[1], 20));
      Console.WriteLine("nul.txt exists: " + File.Exists(@"C:\probe\bin\nul.txt")); return 0;
    }
    if (a.Length > 4) { Follow = a[4].Contains("follow"); LowBox = a[4].Contains("lowbox"); OptOut = a[4].Contains("optout"); }
    if (a[1].StartsWith("map:")) {
      var pairs = new List<string>();
      foreach (var m in a[1].Substring(4).Split(';')) if (m != "") { pairs.Add(m.Split('=')[0]); pairs.Add(m.Split('=')[1].StartsWith("\\") ? m.Split('=')[1].Replace("<own>", @"\Device\NamedPipe\Sessions\" + Process.GetCurrentProcess().SessionId + @"\AppContainerNamedObjects\" + text) : @"\??\" + m.Split('=')[1]); }
      Map = Devices(text, pairs.ToArray()); if (Existing != IntPtr.Zero) Map = IntPtr.Zero; Path = a.Length > 5 ? a[5] : null; a[1] = "none";
    }
    // label, capabilities, folder, commands, how
    var caps = new List<IntPtr>(); foreach (var c in a[1].Split(',')) if (c != "none") { var x = new SecurityIdentifier(c); var b = new byte[x.BinaryLength]; x.GetBinaryForm(b, 0); caps.Add(Keep(b)); } Caps = caps.ToArray();
    foreach (var line in File.ReadAllLines(a[3])) {
      if (line.Trim() == "") continue; var w = Stopwatch.StartNew(); Console.WriteLine("[{0}] {1}\n      -> {2} ({3} ms)", a[0], line, Try(sid, line, a[2]), w.ElapsedMilliseconds); Console.Out.Flush();
    }
    return 0;
  }
}

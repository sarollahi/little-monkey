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

  static IntPtr Keep(byte[] b) { IntPtr p = Marshal.AllocHGlobal(b.Length); Marshal.Copy(b, 0, p, b.Length); return p; }
  static US Text(string s) { return new US { L = (ushort)(s.Length * 2), M = (ushort)(s.Length * 2 + 2), B = Marshal.StringToHGlobalUni(s) }; }
  static OA Object(IntPtr root, string name, string sddl) {
    var sd = new RawSecurityDescriptor(sddl); var b = new byte[sd.BinaryLength]; sd.GetBinaryForm(b, 0); var oa = new OA { L = Marshal.SizeOf(typeof(OA)), R = root, A = 0x40, S = Keep(b) };
    if (name != null) { var u = Text(name); oa.N = Marshal.AllocHGlobal(Marshal.SizeOf(u)); Marshal.StructureToPtr(u, oa.N, false); } return oa;
  }
  // Device names of its own: what is not in here is looked up in the system's list.
  static IntPtr Devices(string container, params string[] pairs) {
    string sddl = "D:(A;;GA;;;" + WindowsIdentity.GetCurrent().User.Value + ")(A;;GR;;;" + container + ")(A;;0x3;;;" + container + ")"; IntPtr dir; var oa = Object(IntPtr.Zero, null, sddl);
    int s = NtCreateDirectoryObject(out dir, 0xF000F, ref oa); if (s < 0) throw new Exception("directory " + s.ToString("x"));
    for (int i = 0; i < pairs.Length; i += 2) { IntPtr link; oa = Object(dir, pairs[i], sddl.Replace("0x3", "0x1")); var t = Text(pairs[i + 1]); s = NtCreateSymbolicLinkObject(out link, 0xF0001, ref oa, ref t); if (s < 0) throw new Exception("link " + s.ToString("x")); }
    return dir;
  }
  static string Run(IntPtr sid, IntPtr devices, string command, string cwd, int seconds) {
    IntPtr r, w; if (!CreatePipe(out r, out w, IntPtr.Zero, 0)) throw new Win32Exception(); SetHandleInformation(w, 1, 1);
    var sa = new SA { n = Marshal.SizeOf(typeof(SA)), inherit = 1 }; IntPtr nul = CreateFileW("NUL", 0x80000000, 3, ref sa, 3, 0, IntPtr.Zero);
    IntPtr size = IntPtr.Zero; InitializeProcThreadAttributeList(IntPtr.Zero, 1, 0, ref size); IntPtr list = Marshal.AllocHGlobal(size); InitializeProcThreadAttributeList(list, 1, 0, ref size);
    IntPtr caps = Marshal.AllocHGlobal(24); Marshal.WriteIntPtr(caps, sid); Marshal.WriteIntPtr(caps, 8, IntPtr.Zero); Marshal.WriteInt64(caps, 16, 0);
    if (!UpdateProcThreadAttribute(list, 0, (IntPtr)0x20009, caps, (IntPtr)24, IntPtr.Zero, IntPtr.Zero)) throw new Win32Exception();
    var si = new SI { cb = Marshal.SizeOf(typeof(SI)), Fl = 0x100, i = nul, o = w, e = w, attributes = list }; PI pi;
    var env = new SortedDictionary<string, string>(StringComparer.OrdinalIgnoreCase); foreach (var k in new[] { "PATH", "PATHEXT", "SystemRoot", "SystemDrive", "ComSpec", "windir", "NUMBER_OF_PROCESSORS", "PROCESSOR_ARCHITECTURE", "OS" }) env[k] = Environment.GetEnvironmentVariable(k);
    string home = cwd + "\\.home"; Directory.CreateDirectory(home); foreach (var k in new[] { "HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "TEMP", "TMP" }) env[k] = home; env["NO_COLOR"] = "1"; env["CI"] = "1"; env["npm_config_update_notifier"] = "false";
    var block = new StringBuilder(); foreach (var p in env) block.Append(p.Key + "=" + p.Value + "\0"); block.Append("\0");
    if (!CreateProcessW(null, new StringBuilder("cmd.exe /D /S /C \"set \"TMP=" + home + "\"&set \"TEMP=" + home + "\"&" + command + "\""), IntPtr.Zero, IntPtr.Zero, true, 0x08080404, Marshal.StringToHGlobalUni(block.ToString()), cwd, ref si, out pi)) { int e = Marshal.GetLastWin32Error(); CloseHandle(w); CloseHandle(r); return "no start, error " + e; }
    CloseHandle(w); CloseHandle(nul); string note = "";
    if (devices != IntPtr.Zero) { int s = NtSetInformationProcess(pi.p, 23, ref devices, 8); if (s < 0) note = "[devices refused " + s.ToString("x") + "] "; }
    IntPtr job = CreateJobObjectW(IntPtr.Zero, IntPtr.Zero); AssignProcessToJobObject(job, pi.p); var text = new StringBuilder();
    var reader = new Thread(() => { try { using (var f = new StreamReader(new FileStream(new Microsoft.Win32.SafeHandles.SafeFileHandle(r, true), FileAccess.Read))) { int c; while ((c = f.Read()) >= 0) lock (text) text.Append((char)c); } } catch { } }); reader.Start();
    ResumeThread(pi.t); bool late = WaitForSingleObject(pi.p, (uint)seconds * 1000) != 0; TerminateJobObject(job, 99); uint code; GetExitCodeProcess(pi.p, out code); reader.Join(2000);
    string t; lock (text) t = text.ToString().Trim().Replace("\r", "").Replace("\n", " | "); if (t.Length > 900) t = t.Substring(0, 450) + " ... " + t.Substring(t.Length - 450);
    return note + (late ? "TIMED OUT " : "exit " + code.ToString("x") + " ") + t;
  }
  static int Main(string[] a) {
    IntPtr sid; int hr = CreateAppContainerProfile("lm.probe", "lm.probe", "lm.probe", IntPtr.Zero, 0, out sid); if (hr != 0) DeriveAppContainerSidFromAppContainerName("lm.probe", out sid);
    string text = new SecurityIdentifier(sid).Value; if (a[0] == "sid") { Console.WriteLine(text); return 0; }
    string cwd = a[2];
    var kinds = new Dictionary<string, IntPtr> { { "as today", IntPtr.Zero } };
    if (a[1] == "devices") {
      kinds.Clear();
      kinds["pipes"] = Devices(text, "PIPE", @"\Device\NamedPipe\LOCAL");
      kinds["pipes+nul"] = Devices(text, "PIPE", @"\Device\NamedPipe\LOCAL", "NUL", @"\Device\Null\x");
    }
    foreach (var k in kinds) foreach (var line in File.ReadAllLines(a[3])) {
      if (line.Trim() == "") continue; Console.WriteLine("[{0} | {1}] {2}\n      -> {3}", a[0], k.Key, line, Run(sid, k.Value, line, cwd, 60)); Console.Out.Flush();
    }
    return 0;
  }
}

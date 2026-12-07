using System.IO;
using System.Runtime.InteropServices;
using System.Runtime.ExceptionServices;

namespace AiDiskCleaner.Native;

/// <summary>
/// Shell 的 <c>IFileOperation</c> 互操作。**只用于「必须进回收站」的删除**：
/// <list type="bullet">
/// <item><c>FOFX_RECYCLEONDELETE</c>（Windows 8+）：删除时送入回收站而不是永久删除；</item>
/// <item><c>FOF_WANTNUKEWARNING</c>：万一真的走到「销毁而非回收」，也要弹警告，
/// 不允许静默销毁（它部分覆盖 <c>FOF_NOCONFIRMATION</c>）；</item>
/// <item><c>FOFX_EARLYFAILURE</c> + <c>FOF_NOERRORUI</c>：单项失败立即整体失败，不继续。</item>
/// </list>
/// 这里刻意**没有**任何永久删除 API（没有 DeleteFile / SHFileOperation 无 ALLOWUNDO 调用）。
/// 旧清理链路的 <see cref="ShellNative.SHFileOperation"/> 行为保持不变，本文件与之隔离。
/// </summary>
internal static class FolderRecycleNative
{
    // FOF flags（shellapi.h）
    public const uint FOF_NOCONFIRMATION = 0x0010;
    public const uint FOF_SILENT = 0x0004;
    public const uint FOF_NOERRORUI = 0x0400;
    public const uint FOF_WANTNUKEWARNING = 0x4000;
    // FOFX flags（shobjidl.h）
    public const uint FOFX_RECYCLEONDELETE = 0x00080000;
    public const uint FOFX_EARLYFAILURE = 0x00100000;

    public const uint RecycleRequiredFlags =
        FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI | FOF_WANTNUKEWARNING
        | FOFX_EARLYFAILURE | FOFX_RECYCLEONDELETE;

    private static readonly Guid ClsidFileOperation = new("3ad05575-8857-4850-9277-11b85bdb8e09");
    private static readonly Guid IidShellItem = new("43826d1e-e718-42ee-bc55-a1e261c37bfe");

    [StructLayout(LayoutKind.Sequential)]
    public struct SHQUERYRBINFO
    {
        public int cbSize;
        public long i64Size;
        public long i64NumItems;
    }

    [DllImport("shell32.dll", CharSet = CharSet.Unicode)]
    private static extern int SHQueryRecycleBin(
        [MarshalAs(UnmanagedType.LPWStr)] string pszRootPath, ref SHQUERYRBINFO pSHQueryRBInfo);

    [DllImport("shell32.dll", CharSet = CharSet.Unicode)]
    private static extern int SHCreateItemFromParsingName(
        [MarshalAs(UnmanagedType.LPWStr)] string pszPath,
        IntPtr pbc,
        ref Guid riid,
        [MarshalAs(UnmanagedType.Interface)] out IShellItemNative ppv);

    /// <summary>卷根（"C:\"）是否支持回收站查询。S_OK 才算可用。</summary>
    public static bool TryQueryRecycleBin(string root, out string tech)
    {
        tech = "";
        try
        {
            var info = new SHQUERYRBINFO { cbSize = Marshal.SizeOf<SHQUERYRBINFO>() };
            int hr = SHQueryRecycleBin(root, ref info);
            if (hr != 0)
            {
                tech = "SHQueryRecycleBin 0x" + hr.ToString("X8");
                return false;
            }
            return true;
        }
        catch (Exception ex)
        {
            tech = ex.GetType().Name + ": " + ex.Message;
            return false;
        }
    }

    /// <summary>
    /// 用 IFileOperation 删除单个路径，并要求必须进回收站。返回 HRESULT（0 = 成功）。
    /// </summary>
    public static void RecycleRequired(string path, Action<string>? preDeleteVerify = null)
    {
        if (Thread.CurrentThread.GetApartmentState() == ApartmentState.STA)
        {
            RecycleRequiredOnSta(path, preDeleteVerify);
            return;
        }

        ExceptionDispatchInfo? failure = null;
        var thread = new Thread(() =>
        {
            try { RecycleRequiredOnSta(path, preDeleteVerify); }
            catch (Exception ex) { failure = ExceptionDispatchInfo.Capture(ex); }
        }) { IsBackground = true };
        thread.SetApartmentState(ApartmentState.STA);
        thread.Start();
        thread.Join();
        failure?.Throw();
    }

    private static void RecycleRequiredOnSta(string path, Action<string>? preDeleteVerify)
    {
        IFileOperationNative? op = null;
        IShellItemNative? item = null;
        var sink = new RecycleProgressSink(Path.GetFullPath(path), preDeleteVerify);
        IntPtr sinkPointer = IntPtr.Zero;
        uint cookie = 0;
        bool advised = false;
        try
        {
            op = CreateFileOperation();
            sinkPointer = Marshal.GetComInterfaceForObject(sink, typeof(IFileOperationProgressSink));
            ThrowIfOperationFailed(op.Advise(sinkPointer, out cookie), "Advise");
            advised = true;
            ThrowIfOperationFailed(op.SetOperationFlags(RecycleRequiredFlags), "SetOperationFlags");
            ThrowIfOperationFailed(op.SetOwnerWindow(IntPtr.Zero), "SetOwnerWindow");

            item = CreateShellItem(path);
            ThrowIfOperationFailed(op.DeleteItem(item, IntPtr.Zero), "DeleteItem");

            int perfHr = op.PerformOperations();
            sink.Failure?.Throw();
            ThrowIfOperationFailed(perfHr, "IFileOperation");

            int abortedHr = op.GetAnyOperationsAborted(out bool aborted);
            ThrowIfOperationFailed(abortedHr, "GetAnyOperationsAborted");
            if (aborted)
                throw new OperationCanceledException("IFileOperation reported aborted")
                {
                    HResult = unchecked((int)0x800704C7), // ERROR_CANCELLED
                };
            if (!sink.Verified)
                throw new UnauthorizedAccessException("Shell did not verify the item before deletion.");
        }
        finally
        {
            try { if (advised) op!.Unadvise(cookie); }
            finally
            {
                if (sinkPointer != IntPtr.Zero) Marshal.Release(sinkPointer);
                Release(item);
                Release(op);
                GC.KeepAlive(sink);
            }
        }
    }

    internal static void ThrowIfOperationFailed(int hr, string operation)
    {
        if (hr == 0) return;
        string message = $"{operation} failed 0x{hr:X8}: {Marshal.GetExceptionForHR(hr)?.Message}";
        if (hr is unchecked((int)0x800704C7) or unchecked((int)0x80004004) or unchecked((int)0x80270000))
            throw new OperationCanceledException(message) { HResult = hr };
        if (hr == unchecked((int)0x80070005))
            throw new UnauthorizedAccessException(message) { HResult = hr };
        throw new IOException(message) { HResult = hr };
    }

    internal static void VerifyPreDeletePath(string canonical, string? shellPath, Action<string>? preDeleteVerify)
    {
        if (string.IsNullOrEmpty(shellPath) || !string.Equals(canonical, shellPath, StringComparison.OrdinalIgnoreCase))
            throw new UnauthorizedAccessException("Shell item filesystem path is unavailable or differs from the approved path.");
        preDeleteVerify?.Invoke(shellPath);
    }

    [ComVisible(true), ClassInterface(ClassInterfaceType.None)]
    private sealed class RecycleProgressSink(string canonical, Action<string>? preDeleteVerify) : IFileOperationProgressSink
    {
        internal ExceptionDispatchInfo? Failure { get; private set; }
        internal bool Verified { get; private set; }

        public int PreDeleteItem(uint dwFlags, IShellItemNative psiItem)
        {
            if (Failure is not null) return unchecked((int)0x80070005);
            IntPtr name = IntPtr.Zero;
            try
            {
                const uint SIGDN_FILESYSPATH = 0x80058000;
                if (psiItem.GetDisplayName(SIGDN_FILESYSPATH, out name) < 0 || name == IntPtr.Zero)
                    throw new UnauthorizedAccessException("Cannot resolve Shell item filesystem path.");
                VerifyPreDeletePath(canonical, Marshal.PtrToStringUni(name), preDeleteVerify);
                Verified = true;
                return 0;
            }
            catch (Exception ex)
            {
                // Preserve the managed protection/cancellation reason across the COM HRESULT boundary.
                Failure = ExceptionDispatchInfo.Capture(ex);
                return unchecked((int)0x80070005); // E_ACCESSDENIED cancels all queued operations.
            }
            finally { if (name != IntPtr.Zero) Marshal.FreeCoTaskMem(name); }
        }

        public int StartOperations() => 0;
        public int FinishOperations(int hrResult) => 0;
        public int PreRenameItem(uint flags, IntPtr item, string name) => 0;
        public int PostRenameItem(uint flags, IntPtr item, string name, int hr, IntPtr created) => 0;
        public int PreMoveItem(uint flags, IntPtr item, IntPtr destination, string name) => 0;
        public int PostMoveItem(uint flags, IntPtr item, IntPtr destination, string name, int hr, IntPtr created) => 0;
        public int PreCopyItem(uint flags, IntPtr item, IntPtr destination, string name) => 0;
        public int PostCopyItem(uint flags, IntPtr item, IntPtr destination, string name, int hr, IntPtr created) => 0;
        public int PostDeleteItem(uint flags, IntPtr item, int hr, IntPtr created) => 0;
        public int PreNewItem(uint flags, IntPtr destination, string name) => 0;
        public int PostNewItem(uint flags, IntPtr destination, string name, string template, uint attributes, int hr, IntPtr created) => 0;
        public int UpdateProgress(uint total, uint soFar) => 0;
        public int ResetTimer() => 0;
        public int PauseTimer() => 0;
        public int ResumeTimer() => 0;
    }

    private static IFileOperationNative CreateFileOperation()
    {
        var type = Type.GetTypeFromCLSID(ClsidFileOperation)
            ?? throw new PlatformNotSupportedException("IFileOperation CLSID is not registered");
        return (IFileOperationNative)Activator.CreateInstance(type)!;
    }

    private static IShellItemNative CreateShellItem(string path)
    {
        var iid = IidShellItem;
        ThrowIfOperationFailed(SHCreateItemFromParsingName(path, IntPtr.Zero, ref iid, out var item),
            "SHCreateItemFromParsingName");
        return item;
    }

    private static void Release(object? comObject)
    {
        if (comObject == null || !Marshal.IsComObject(comObject)) return;
        try { Marshal.ReleaseComObject(comObject); }
        catch { /* 释放失败不影响结果 */ }
    }

    [ComImport, Guid("947aab5f-0a5c-4c13-b4d6-4bf7836fc9f8"),
     InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IFileOperationNative
    {
        [PreserveSig] int Advise(IntPtr pfops, out uint pdwCookie);
        [PreserveSig] int Unadvise(uint dwCookie);
        [PreserveSig] int SetOperationFlags(uint dwOperationFlags);
        [PreserveSig] int SetProgressMessage([MarshalAs(UnmanagedType.LPWStr)] string pszMessage);
        [PreserveSig] int SetProgressDialog(IntPtr popd);
        [PreserveSig] int SetProperties(IntPtr pproparray);
        [PreserveSig] int SetOwnerWindow(IntPtr hwndOwner);
        [PreserveSig] int ApplyPropertiesToItem(IntPtr psiItem);
        [PreserveSig] int ApplyPropertiesToItems(IntPtr punkItems);
        [PreserveSig] int RenameItem(IntPtr psiItem, [MarshalAs(UnmanagedType.LPWStr)] string pszNewName, IntPtr pfopsItem);
        [PreserveSig] int RenameItems(IntPtr pUnkItems, [MarshalAs(UnmanagedType.LPWStr)] string pszNewName);
        [PreserveSig] int MoveItem(IntPtr psiItem, IntPtr psiDestinationFolder, [MarshalAs(UnmanagedType.LPWStr)] string pszNewName, IntPtr pfopsItem);
        [PreserveSig] int MoveItems(IntPtr punkItems, IntPtr psiDestinationFolder);
        [PreserveSig] int CopyItem(IntPtr psiItem, IntPtr psiDestinationFolder, [MarshalAs(UnmanagedType.LPWStr)] string pszCopyName, IntPtr pfopsItem);
        [PreserveSig] int CopyItems(IntPtr punkItems, IntPtr psiDestinationFolder);
        [PreserveSig] int DeleteItem(IShellItemNative psiItem, IntPtr pfopsItem);
        [PreserveSig] int DeleteItems(IntPtr punkItems);
        [PreserveSig] int NewItem(IntPtr psiDestinationFolder, uint dwFileAttributes,
            [MarshalAs(UnmanagedType.LPWStr)] string pszName,
            [MarshalAs(UnmanagedType.LPWStr)] string pszTemplateName, IntPtr pfopsItem);
        [PreserveSig] int PerformOperations();
        [PreserveSig] int GetAnyOperationsAborted([MarshalAs(UnmanagedType.Bool)] out bool pfAnyOperationsAborted);
    }

}

// Public visibility is required for the managed COM callback interface; the sink stays private.
// shobjidl_core.h: preserve the SDK vtable order, including unused callbacks.
[ComVisible(true), Guid("04b0f1a7-9490-44bc-96e1-4296a31252e2"),
 InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
public interface IFileOperationProgressSink
{
    [PreserveSig] int StartOperations();
    [PreserveSig] int FinishOperations(int hrResult);
    [PreserveSig] int PreRenameItem(uint flags, IntPtr item, [MarshalAs(UnmanagedType.LPWStr)] string name);
    [PreserveSig] int PostRenameItem(uint flags, IntPtr item, [MarshalAs(UnmanagedType.LPWStr)] string name, int hr, IntPtr created);
    [PreserveSig] int PreMoveItem(uint flags, IntPtr item, IntPtr destination, [MarshalAs(UnmanagedType.LPWStr)] string name);
    [PreserveSig] int PostMoveItem(uint flags, IntPtr item, IntPtr destination, [MarshalAs(UnmanagedType.LPWStr)] string name, int hr, IntPtr created);
    [PreserveSig] int PreCopyItem(uint flags, IntPtr item, IntPtr destination, [MarshalAs(UnmanagedType.LPWStr)] string name);
    [PreserveSig] int PostCopyItem(uint flags, IntPtr item, IntPtr destination, [MarshalAs(UnmanagedType.LPWStr)] string name, int hr, IntPtr created);
    [PreserveSig] int PreDeleteItem(uint dwFlags, IShellItemNative psiItem);
    [PreserveSig] int PostDeleteItem(uint flags, IntPtr item, int hr, IntPtr created);
    [PreserveSig] int PreNewItem(uint flags, IntPtr destination, [MarshalAs(UnmanagedType.LPWStr)] string name);
    [PreserveSig] int PostNewItem(uint flags, IntPtr destination, [MarshalAs(UnmanagedType.LPWStr)] string name,
        [MarshalAs(UnmanagedType.LPWStr)] string template, uint attributes, int hr, IntPtr created);
    [PreserveSig] int UpdateProgress(uint total, uint soFar);
    [PreserveSig] int ResetTimer();
    [PreserveSig] int PauseTimer();
    [PreserveSig] int ResumeTimer();
}

[ComImport, Guid("43826d1e-e718-42ee-bc55-a1e261c37bfe"),
 InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
public interface IShellItemNative
{
    [PreserveSig] int BindToHandler(IntPtr pbc, ref Guid bhid, ref Guid riid, out IntPtr ppv);
    [PreserveSig] int GetParent(out IShellItemNative ppsi);
    [PreserveSig] int GetDisplayName(uint sigdnName, out IntPtr ppszName);
    [PreserveSig] int GetAttributes(uint sfgaoMask, out uint psfgaoAttribs);
    [PreserveSig] int Compare(IShellItemNative psi, uint hint, out int piOrder);
}

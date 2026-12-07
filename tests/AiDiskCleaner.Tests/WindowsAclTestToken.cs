using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Security.Principal;
using Microsoft.Win32.SafeHandles;
using Xunit;

namespace AiDiskCleaner.Tests;

internal static class WindowsAclTestToken
{
    internal static SafeAccessTokenHandle Create(WindowsIdentity identity)
    {
        // Backup/restore privileges can bypass Deny ACLs in elevated test hosts.
        Assert.True(CreateRestrictedToken(identity.AccessToken, 1, 0, IntPtr.Zero, 0, IntPtr.Zero,
            0, IntPtr.Zero, out var token), new Win32Exception(Marshal.GetLastWin32Error()).Message);
        return token;
    }

    [DllImport("advapi32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool CreateRestrictedToken(SafeAccessTokenHandle existingToken, uint flags,
        uint disableSidCount, IntPtr sidsToDisable, uint deletePrivilegeCount, IntPtr privilegesToDelete,
        uint restrictedSidCount, IntPtr sidsToRestrict, out SafeAccessTokenHandle newToken);
}

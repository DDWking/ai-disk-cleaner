using System.IO;
using AiDiskCleaner.Core.Execution;
using Xunit;

namespace AiDiskCleaner.Tests.Execution;

public sealed class LockDetectionRegressionTests
{
    [Theory]
    [InlineData(5)]
    [InlineData(87)]
    [InlineData(32)]
    [InlineData(33)]
    public void FailedRestartManagerAndUnverifiableShareProbeFailClosed(int error)
    {
        var path = Path.GetTempFileName();
        try
        {
            var detector = new RestartManagerLockDetector
            {
                RestartManagerQuery = (_, _, _, _, _) => "RmGetList failed / exhausted ERROR_MORE_DATA retries.",
                ShareProbe = _ => error,
            };
            var result = detector.CheckLocks(path);
            Assert.True(result.IsLocked);
            Assert.NotEmpty(result.LockingProcesses);
            Assert.Contains("RmGetList", result.DiagnosticNote);
        }
        finally { File.Delete(path); }
    }

    [Fact]
    public void SuccessfulFallbackCanVerifyAccessAfterRestartManagerFailure()
    {
        var path = Path.GetTempFileName();
        try
        {
            var detector = new RestartManagerLockDetector
            {
                RestartManagerQuery = (_, _, _, _, _) => "RmGetList unavailable.",
                ShareProbe = _ => 0,
            };
            Assert.False(detector.CheckLocks(path).IsLocked);
        }
        finally { File.Delete(path); }
    }

    [Theory]
    [InlineData(234, 4)]
    [InlineData(5, 1)]
    public void RestartManagerListFailureAndExhaustionAreReported(int error, int expectedCalls)
    {
        var calls = 0;
        int Read(uint session, out uint needed, ref uint count, ExecutionNative.RM_PROCESS_INFO[]? processes, out uint reboot)
        {
            calls++;
            needed = 1;
            reboot = 0;
            return error;
        }
        var result = RestartManagerLockDetector.ReadRestartManagerList(0, new HashSet<string>(), Read);
        Assert.Equal(error, result);
        Assert.Equal(expectedCalls, calls);
    }
}

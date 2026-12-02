using System.IO;
using System.Runtime.CompilerServices;
using System.Text;

namespace AiDiskCleaner.Core.Llm;

/// <summary>
/// A single dispatched Server-Sent Events (SSE) frame.
/// </summary>
public readonly record struct SseFrame(string? EventType, string Data);

/// <summary>
/// Spec-compliant streaming SSE frame parser handling LF/CRLF, event types,
/// multi-line data joined by '\n', comment heartbeats, blank-line dispatch, and EOF flush.
/// </summary>
public static class SseFrameReader
{
    public static async IAsyncEnumerable<SseFrame> ReadFramesAsync(
        Stream stream,
        [EnumeratorCancellation] CancellationToken ct = default)
    {
        ArgumentNullException.ThrowIfNull(stream);

        using var reader = new StreamReader(
            stream,
            new UTF8Encoding(encoderShouldEmitUTF8Identifier: false),
            detectEncodingFromByteOrderMarks: true,
            bufferSize: 8192,
            leaveOpen: true);

        string? currentEvent = null;
        var dataBuilder = new StringBuilder();
        bool hasData = false;

        while (true)
        {
            ct.ThrowIfCancellationRequested();
            string? line = await reader.ReadLineAsync(ct).ConfigureAwait(false);
            if (line is null)
            {
                break;
            }

            if (line.Length == 0)
            {
                if (hasData)
                {
                    yield return new SseFrame(currentEvent, dataBuilder.ToString());
                    dataBuilder.Clear();
                    hasData = false;
                }

                currentEvent = null;
                continue;
            }

            // Comment / heartbeat line starting with ':'
            if (line[0] == ':')
            {
                continue;
            }

            int colonIndex = line.IndexOf(':');
            string field;
            string value;
            if (colonIndex < 0)
            {
                field = line;
                value = string.Empty;
            }
            else
            {
                field = line[..colonIndex];
                value = line[(colonIndex + 1)..];
                // WHATWG SSE spec: strip at most one leading U+0020 space after ':'
                if (value.Length > 0 && value[0] == ' ')
                {
                    value = value[1..];
                }
            }

            switch (field)
            {
                case "event":
                    currentEvent = value;
                    break;
                case "data":
                    if (hasData)
                    {
                        dataBuilder.Append('\n');
                    }
                    else
                    {
                        hasData = true;
                    }

                    dataBuilder.Append(value);
                    break;
            }
        }

        // Flush any buffered frame when stream ends without a trailing blank line.
        if (hasData)
        {
            yield return new SseFrame(currentEvent, dataBuilder.ToString());
        }
    }
}

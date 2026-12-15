// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

using System.Runtime.InteropServices;
using System.Text;
using Microsoft.Win32.SafeHandles;

namespace FinePrint;

/// <summary>Native ABI failure with the error code defined in fineprint.h.</summary>
public sealed class EngineException(int code, string message) : Exception(message)
{
    public int Code { get; } = code;
}

internal sealed class EngineHandle : SafeHandleZeroOrMinusOneIsInvalid
{
    public EngineHandle() : base(true) { }

    protected override bool ReleaseHandle()
    {
        Native.Free(handle);
        return true;
    }
}

internal static class Native
{
    private const string Library = "fineprint_ffi";

    [StructLayout(LayoutKind.Sequential)]
    internal readonly struct Result
    {
        private readonly int code;
        private readonly IntPtr data;
        private readonly nuint length;

        internal byte[] Take()
        {
            try
            {
                var bytes = new byte[checked((int)length)];
                if (bytes.Length > 0)
                    Marshal.Copy(data, bytes, 0, bytes.Length);
                return code == 0 ? bytes : throw new EngineException(code, Encoding.UTF8.GetString(bytes));
            }
            finally
            {
                FreeBuffer(data, length);
            }
        }
    }

    [DllImport(Library, EntryPoint = "fp_engine_new", CallingConvention = CallingConvention.Cdecl)]
    internal static extern EngineHandle New();

    [DllImport(Library, EntryPoint = "fp_engine_free", CallingConvention = CallingConvention.Cdecl)]
    internal static extern void Free(IntPtr engine);

    [DllImport(Library, EntryPoint = "fp_buffer_free", CallingConvention = CallingConvention.Cdecl)]
    private static extern void FreeBuffer(IntPtr buffer, nuint length);

    [DllImport(Library, EntryPoint = "fp_call", CallingConvention = CallingConvention.Cdecl)]
    internal static extern Result Call(EngineHandle engine, uint encoding,
        [MarshalAs(UnmanagedType.LPUTF8Str)] string method, byte[] data, nuint length);

    [DllImport(Library, EntryPoint = "fp_import", CallingConvention = CallingConvention.Cdecl)]
    internal static extern Result Import(EngineHandle engine, uint encoding,
        [MarshalAs(UnmanagedType.LPUTF8Str)] string method, byte[] data, nuint length);

    [DllImport(Library, EntryPoint = "fp_export", CallingConvention = CallingConvention.Cdecl)]
    internal static extern Result Export(EngineHandle engine,
        [MarshalAs(UnmanagedType.LPUTF8Str)] string method, ulong session);
}

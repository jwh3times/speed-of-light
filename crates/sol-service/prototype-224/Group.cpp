// Disposable #224. Only the session-zero trial broker uses this helper.
#include <windows.h>

static bool Alone()
{
    DWORD members[2]{};
    return GetConsoleProcessList(members, 2) == 1 && members[0] == GetCurrentProcessId();
}

// The caller holds the pinned executable open, and owns both output pipes.
extern "C" __declspec(dllexport)
DWORD LaunchGroup(wchar_t* command, HANDLE output, HANDLE errors, HANDLE* process, DWORD* group)
{
    if (!Alone() && !AllocConsole()) return GetLastError();
    if (!Alone()) return ERROR_ACCESS_DENIED;

    SECURITY_ATTRIBUTES sa{sizeof(sa), nullptr, TRUE};
    HANDLE input = CreateFileW(L"NUL", GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE,
        &sa, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
    if (input == INVALID_HANDLE_VALUE) return GetLastError();
    HANDLE handles[] = { input, output, errors };
    SIZE_T bytes = 0;
    InitializeProcThreadAttributeList(nullptr, 1, 0, &bytes);
    auto list = static_cast<LPPROC_THREAD_ATTRIBUTE_LIST>(HeapAlloc(GetProcessHeap(), 0, bytes));
    DWORD result = ERROR_OUTOFMEMORY;
    if (list && InitializeProcThreadAttributeList(list, 1, 0, &bytes)) {
        STARTUPINFOEXW si{};
        si.StartupInfo.cb = sizeof(si);
        si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        si.StartupInfo.hStdInput = input;
        si.StartupInfo.hStdOutput = output;
        si.StartupInfo.hStdError = errors;
        si.lpAttributeList = list;
        PROCESS_INFORMATION child{};
        if (UpdateProcThreadAttribute(list, 0, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
                handles, sizeof(handles), nullptr, nullptr) &&
            CreateProcessW(L"C:\\Sol224Trial\\PresentMon-2.6.1-x64.exe", command,
                nullptr, nullptr, TRUE, EXTENDED_STARTUPINFO_PRESENT | CREATE_NEW_PROCESS_GROUP,
                nullptr, L"C:\\Sol224Trial", &si.StartupInfo, &child)) {
            CloseHandle(child.hThread);
            *process = child.hProcess;
            *group = child.dwProcessId;
            result = ERROR_SUCCESS;
        } else result = GetLastError();
        DeleteProcThreadAttributeList(list);
    }
    if (list) HeapFree(GetProcessHeap(), 0, list);
    CloseHandle(input);
    return result;
}

// Refuse a different process, extra console members or an exited group leader.
// The process handle stays open through the signal. Never broadcast or stop ETW by name.
extern "C" __declspec(dllexport)
DWORD BreakGroup(HANDLE process, DWORD group)
{
    DWORD ids[3]{};
    DWORD self = GetCurrentProcessId();
    if (!group || group == self || GetProcessId(process) != group ||
        GetConsoleProcessList(ids, 3) != 2 ||
        !((ids[0] == group && ids[1] == self) || (ids[1] == group && ids[0] == self)) ||
        WaitForSingleObject(process, 0) != WAIT_TIMEOUT) return ERROR_INVALID_HANDLE;
    return GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, group) ? ERROR_SUCCESS : GetLastError();
}

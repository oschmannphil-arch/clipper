// Nur für Testrechner ohne Grafikkarte: steht dort als ffmpeg.exe neben clipper und startet das echte aus dem Ordner „bild“, in dem
// auch d3d11.dll liegt. Die lädt ffmpeg nur, wenn es gleich zu Beginn ein Gerät anlegt. Beendet clipper die Hülle, endet auch das echte.
// Bauen: gcc -O1 -municode -o ffmpeg.exe huelle.c
#include <windows.h>
#include <wchar.h>
int wmain(void) {
    static wchar_t path[MAX_PATH], line[40000];
    GetModuleFileNameW(0, path, MAX_PATH); wcscpy(wcsrchr(path, L'\\'), L"\\bild\\echt.exe");
    wchar_t *args = GetCommandLineW(); int quoted = *args == L'"';
    for (args += quoted; *args && *args != (quoted ? L'"' : L' '); args++); // hinter den Programmnamen
    swprintf(line, 40000, L"\"%ls\" -init_hw_device d3d11va=x %ls", path, args + quoted);
    HANDLE job = CreateJobObjectW(0, 0); JOBOBJECT_EXTENDED_LIMIT_INFORMATION limit = { .BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE };
    SetInformationJobObject(job, JobObjectExtendedLimitInformation, &limit, sizeof limit);
    STARTUPINFOW start = { .cb = sizeof start, .dwFlags = STARTF_USESTDHANDLES, .hStdInput = GetStdHandle(STD_INPUT_HANDLE),
        .hStdOutput = GetStdHandle(STD_OUTPUT_HANDLE), .hStdError = GetStdHandle(STD_ERROR_HANDLE) };
    PROCESS_INFORMATION child; DWORD code = 1;
    if (!CreateProcessW(path, line, 0, 0, TRUE, CREATE_SUSPENDED | CREATE_NO_WINDOW, 0, 0, &start, &child)) return 1;
    AssignProcessToJobObject(job, child.hProcess); ResumeThread(child.hThread);
    CloseHandle(start.hStdInput); CloseHandle(start.hStdOutput); // sonst merkt clipper nicht, dass das echte zu Ende ist
    WaitForSingleObject(child.hProcess, INFINITE); GetExitCodeProcess(child.hProcess, &code);
    return code;
}

// Nur für Testrechner ohne Grafikkarte: steht dort als ffmpeg.exe neben clipper und startet das echte aus dem Ordner „bild“, in dem
// auch d3d11.dll liegt. Die lädt ffmpeg nur, wenn es gleich zu Beginn ein Gerät anlegt. Beendet clipper die Hülle, endet auch das echte.
// Dateien neben dem echten stellen Fehler nach: „ohne“ lässt alle schnellen Wege ausfallen, „fenster-fehlt“ die Aufnahme von Fenstern,
// mit „bildschirm-haengt“ zeigt die des Bildschirms immer dasselbe Testbild, und mit „nvenc“ gibt es einen Encoder der Grafikkarte, der nur
// zwölf Bilder pro Sekunde schafft, wenn er sie selbst umrechnen muss.
// Bauen: gcc -O1 -municode -o ffmpeg.exe huelle.c -lgdi32
#include <windows.h>
#include <wchar.h>
LONG WINAPI D3DKMTSetProcessSchedulingPriorityClass(HANDLE, int);
static wchar_t path[MAX_PATH], line[40000];
static int flag(const wchar_t *name) {
    wchar_t file[MAX_PATH]; wcscpy(file, path); wcscpy(wcsrchr(file, L'\\') + 1, name);
    return GetFileAttributesW(file) != INVALID_FILE_ATTRIBUTES;
}
static void swap(const wchar_t *from, const wchar_t *until, const wchar_t *to) { // alles ab `from` bis vor `until`
    static wchar_t rest[40000]; wchar_t *at = wcsstr(line, from), *end = at ? wcsstr(at, until) : 0;
    if (end) { wcscpy(rest, end); wcscpy(at, to); wcscat(at, rest); }
}
int wmain(void) {
    D3DKMTSetProcessSchedulingPriorityClass(GetCurrentProcess(), 2); // „normal“. Wer die Grafikkarte nie benutzt, bekommt auch von clipper keinen Vorrang.
    GetModuleFileNameW(0, path, MAX_PATH); wcscpy(wcsrchr(path, L'\\'), L"\\bild\\echt.exe");
    wchar_t *args = GetCommandLineW(); int quoted = *args == L'"';
    for (args += quoted; *args && *args != (quoted ? L'"' : L' '); args++); // hinter den Programmnamen
    swprintf(line, 40000, L"\"%ls\" -init_hw_device d3d11va=x %ls", path, args + quoted);
    if (flag(L"ohne") && (wcsstr(line, L"gfxcapture=") || wcsstr(line, L"ddagrab="))) return 1;
    if (flag(L"fenster-fehlt") && wcsstr(line, L"gfxcapture=hwnd")) return 1;
    if (flag(L"bildschirm-haengt") && wcsstr(line, L"gfxcapture=hmonitor")) {
        swap(L"gfxcapture=hmonitor", L" ", L"smptebars=s=1024x768:r=60,realtime"); swap(L"hwdownload,format=bgra,", L"format=", L"");
    }
    if (flag(L"nvenc") && wcsstr(line, L"h264_nvenc")) {
        if (!wcsstr(line, L"hwdownload")) {
            swap(L"trim=start=0 -c:v h264_nvenc", L" -preset", L"trim=start=0,fps=12,hwdownload,format=bgra,format=yuv420p -c:v libx264");
            swap(L"-c:v h264_nvenc", L" -preset", L"-vf hwdownload,format=bgra,format=yuv420p -c:v libx264");
        }
        swap(L"-c:v h264_nvenc", L" -preset", L"-c:v libx264"); swap(L"-preset p4", L" -forced-idr", L"-preset superfast -tune zerolatency -threads 2");
    }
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

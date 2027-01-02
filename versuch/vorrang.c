// Darf ein Programm ohne Admin-Rechte sich oder einem Kindprozess Vorrang auf der Grafikkarte geben?
#include <windows.h>
#include <stdio.h>
typedef LONG (WINAPI *Set)(HANDLE, int);
typedef LONG (WINAPI *Get)(HANDLE, int *);
int main(int argc, char **argv) {
    FILE *f = fopen(argv[1], "a");
    HMODULE g = LoadLibraryA("gdi32.dll");
    Set set = (Set)(void *)GetProcAddress(g, "D3DKMTSetProcessSchedulingPriorityClass");
    Get get = (Get)(void *)GetProcAddress(g, "D3DKMTGetProcessSchedulingPriorityClass");
    HANDLE token; TOKEN_ELEVATION e = {0}; DWORD n;
    OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &token);
    GetTokenInformation(token, TokenElevation, &e, sizeof e, &n);
    LUID luid; PRIVILEGE_SET p = {1, PRIVILEGE_SET_ALL_NECESSARY}; BYTE buf[4096]; int has = 0;
    LookupPrivilegeValueA(NULL, "SeIncreaseBasePriorityPrivilege", &luid);
    GetTokenInformation(token, TokenPrivileges, buf, sizeof buf, &n);
    TOKEN_PRIVILEGES *t = (void *)buf;
    for (DWORD i = 0; i < t->PrivilegeCount; i++) has |= t->Privileges[i].Luid.LowPart == luid.LowPart;
    (void)p;
    fprintf(f, "MESSUNG %s: erhoeht=%lu Recht=%d\n", argv[2], e.TokenIsElevated, has);
    STARTUPINFOA si = {sizeof si}; PROCESS_INFORMATION pi;
    char cmd[] = "mit\\ffmpeg.exe -v error -init_hw_device d3d11va=x -f lavfi -i gfxcapture=monitor_idx=0 -t 9 -f null -";
    BOOL ok = CreateProcessA(NULL, cmd, NULL, NULL, FALSE, CREATE_NO_WINDOW, NULL, NULL, &si, &pi);
    for (int i = 0; ok && i < 12; i++) { // ab wann klappt es nach dem Start?
        int now = -1; LONG r = set(pi.hProcess, 4); get(pi.hProcess, &now);
        fprintf(f, "MESSUNG %s: ffmpeg hoch nach %d ms -> %08lx, danach %d\n", argv[2], i * 20, r, now); Sleep(20);
    }
    Sleep(2500); { int now = -1; get(pi.hProcess, &now); DWORD code = 0; GetExitCodeProcess(pi.hProcess, &code);
        fprintf(f, "MESSUNG %s: spaeter noch %d, laeuft %d\n", argv[2], now, code == STILL_ACTIVE); }
    const char *names[] = {"leerlauf", "niedrig", "normal", "ueber normal", "hoch", "echtzeit"};
    for (int c = 3; c <= 5; c++) {
        int now = -1; LONG own = set(GetCurrentProcess(), c); get(GetCurrentProcess(), &now);
        fprintf(f, "MESSUNG %s: selbst %s -> %08lx, danach %d\n", argv[2], names[c], own, now);
        if (ok) { now = -1; LONG child = set(pi.hProcess, c); get(pi.hProcess, &now);
            fprintf(f, "MESSUNG %s: ffmpeg %s -> %08lx, danach %d\n", argv[2], names[c], child, now); }
    }
    if (ok) TerminateProcess(pi.hProcess, 0);
    fprintf(f, "MESSUNG %s: fertig\n", argv[2]);
    fclose(f);
    return 0;
}

/* A stand-in for libXxf86vm for a server without the XFree86-VidModeExtension (Xvfb): one
   1024x768 mode, every other call succeeds and does nothing. */
typedef struct {
    unsigned int dotclock;
    unsigned short hdisplay, hsyncstart, hsyncend, htotal, hskew;
    unsigned short vdisplay, vsyncstart, vsyncend, vtotal;
    unsigned int flags;
    int privsize;
    int *private;
} Mode;
static Mode mode = {65000, 1024, 1048, 1184, 1344, 0, 768, 771, 777, 806, 0, 0, 0};
static Mode *modes[1] = {&mode};
int XF86VidModeQueryVersion(void *dpy, int *major, int *minor) { *major = 2; *minor = 2; return 1; }
int XF86VidModeGetAllModeLines(void *dpy, int screen, int *count, Mode ***list) { *count = 1; *list = modes; return 1; }
int XF86VidModeSetViewPort(void *dpy, int screen, int x, int y) { return 1; }
int XF86VidModeSwitchToMode(void *dpy, int screen, Mode *m) { return 1; }
int XF86VidModeQueryExtension(void *dpy, int *e, int *x) { *e = 0; *x = 0; return 1; }
int XF86VidModeGetModeLine(void *dpy, int screen, int *dot, Mode *m) { *dot = 65000; *m = mode; return 1; }

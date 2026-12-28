// Build from a VC environment: cl /O2 /EHsc smooth2-capture.cpp d3d11.lib dxgi.lib user32.lib gdi32.lib
// Run in the disposable lab directory: smooth2-capture.exe base.exe runName
// Only capture the lab window on an opaque test matte. Frame ID is embedded in the canvas.
#define NOMINMAX
#include <windows.h>
#include <d3d11.h>
#include <dxgi1_2.h>
#include <wrl/client.h>
#include <cstdio>
#include <string>
#include <vector>
using Microsoft::WRL::ComPtr;
constexpr int W=1536,H=960, STEP=3;
struct Frame { double t; int acc,id,dx,dy; RECT rect; int edge; std::vector<unsigned> pixels; };
static void check(HRESULT hr) { if(FAILED(hr)) {fprintf(stderr,"DXGI failed: %08lx\n",hr);exit(1);} }
static LRESULT CALLBACK proc(HWND h,UINT msg,WPARAM a,LPARAM b) {
    if(msg==WM_PAINT) { PAINTSTRUCT p; auto dc=BeginPaint(h,&p); FillRect(dc,&p.rcPaint,(HBRUSH)GetClassLongPtr(h,GCLP_HBRBACKGROUND));EndPaint(h,&p);return 0; }
    return DefWindowProc(h,msg,a,b);
}
int wmain(int argc, wchar_t** argv) {
    if(argc!=3) return 2;
    SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    RECT area;SystemParametersInfo(SPI_GETWORKAREA,0,&area,0);
    int cx=(area.right+area.left)/2,cy=(area.top+area.bottom)/2;
    if(cx<W/2 || cy<H/2) return 3;
    ComPtr<IDXGIFactory1> factory;check(CreateDXGIFactory1(IID_PPV_ARGS(&factory)));
    ComPtr<ID3D11Device> dev; ComPtr<ID3D11DeviceContext> ctx; ComPtr<IDXGIOutputDuplication> dup;
    for(int i=0;!dup;i++) {
        ComPtr<IDXGIAdapter1> gpu;check(factory->EnumAdapters1(i,&gpu));
        for(int j=0;!dup;j++) {
            ComPtr<IDXGIOutput> out;if(FAILED(gpu->EnumOutputs(j,&out)))break;
            DXGI_OUTPUT_DESC d;check(out->GetDesc(&d));
            if(!d.AttachedToDesktop||d.DesktopCoordinates.left||d.DesktopCoordinates.top)continue;
            check(D3D11CreateDevice(gpu.Get(),D3D_DRIVER_TYPE_UNKNOWN,nullptr,0,nullptr,0,D3D11_SDK_VERSION,&dev,nullptr,&ctx));
            ComPtr<IDXGIOutput1> out1;check(out.As(&out1));check(out1->DuplicateOutput(dev.Get(),&dup));
        }
    }
    D3D11_TEXTURE2D_DESC desc={W,H,1,1,DXGI_FORMAT_B8G8R8A8_UNORM,{1,0},D3D11_USAGE_STAGING,0,D3D11_CPU_ACCESS_READ,0};
    ComPtr<ID3D11Texture2D> stage;check(dev->CreateTexture2D(&desc,nullptr,&stage));
    D3D11_BOX box={UINT(cx-W/2),UINT(cy-H/2),0,UINT(cx+W/2),UINT(cy+H/2),1};
    WNDCLASS wc={};wc.hInstance=GetModuleHandle(nullptr);wc.lpfnWndProc=proc;wc.lpszClassName=L"smooth2-matte";
    wc.hbrBackground=CreateSolidBrush(RGB(44,55,72));RegisterClass(&wc);
    auto mat=CreateWindowEx(WS_EX_TOPMOST|WS_EX_TOOLWINDOW|WS_EX_NOACTIVATE,wc.lpszClassName,L"",WS_POPUP,box.left,box.top,W,H,nullptr,nullptr,wc.hInstance,nullptr);
    if(!mat)return 4; ShowWindow(mat,SW_SHOWNOACTIVATE);UpdateWindow(mat);
    STARTUPINFOW si={sizeof(si)};PROCESS_INFORMATION pi={};
    if(!CreateProcessW(argv[1],nullptr,nullptr,nullptr,FALSE,0,nullptr,nullptr,&si,&pi))return 5;
    HWND win=nullptr;LARGE_INTEGER freq; QueryPerformanceFrequency(&freq);
    std::vector<Frame> frames; auto start=GetTickCount64();
    while(GetTickCount64()-start<8500 && WaitForSingleObject(pi.hProcess,0)==WAIT_TIMEOUT) {
        MSG msg;while(PeekMessage(&msg,nullptr,0,0,PM_REMOVE)){TranslateMessage(&msg);DispatchMessage(&msg);}
        if(!win){ auto h=FindWindowW(nullptr,L"smooth2-lab");DWORD pid=0;GetWindowThreadProcessId(h,&pid); if(pid==pi.dwProcessId)win=h; }
        DXGI_OUTDUPL_FRAME_INFO info={}; ComPtr<IDXGIResource> res;
        auto hr=dup->AcquireNextFrame(20,&info,&res);if(hr==DXGI_ERROR_WAIT_TIMEOUT)continue;check(hr);
        if(!win || !info.LastPresentTime.QuadPart || !IsWindowVisible(win)) {dup->ReleaseFrame();continue;}
        Frame f={};f.t=1000.0*info.LastPresentTime.QuadPart/freq.QuadPart;f.acc=info.AccumulatedFrames;GetWindowRect(win,&f.rect);
        ComPtr<ID3D11Texture2D> tex;check(res.As(&tex));ctx->CopySubresourceRegion(stage.Get(),0,0,0,0,tex.Get(),0,&box);
        dup->ReleaseFrame();D3D11_MAPPED_SUBRESOURCE map;check(ctx->Map(stage.Get(),0,D3D11_MAP_READ,0,&map));
        auto row=[&](int y){return (unsigned*)((char*)map.pData+y*map.RowPitch);};
        for(int y=H/2-50;y<H/2+106 && !f.id;y++)for(int x=W/2-145;x<W/2+80;x++) {
            unsigned c=row(y)[x]; if((c&0xffffff)!=0xff00ff)continue;
            f.dx=x+22-W/2;f.dy=y-40-H/2;
            for(int bit=0;bit<10;bit++) if(row(y+1)[x+6+4*bit]&0x8000)f.id|=1<<bit;
            break;
        }
        // Sample an empty horizontal line near the midline (sufficient contrast after fade-in).
        for(int x=0;x<W/2;x++)if(((row(H/2-30)[x]>>16)&255)>75){f.edge=W/2-x;break;}
        if(f.id && frames.size()<850 && (row(0)[0]&0xffffff)==0x2c3748 && (row(H-1)[W-1]&0xffffff)==0x2c3748) {
            f.pixels.resize(W/STEP*H/STEP);
            for(int y=0;y<H;y+=STEP){auto src=row(y), dst=&f.pixels[y/STEP*(W/STEP)];for(int x=0;x<W;x+=STEP)*dst++=src[x];}
            frames.push_back(std::move(f));
        }
        ctx->Unmap(stage.Get(),0);
    }
    if(win && IsWindow(win))PostMessage(win,WM_CLOSE,0,0);
    DestroyWindow(mat);
    std::wstring name=argv[2];auto csv=_wfopen((name+L".csv").c_str(),L"w");auto raw=_wfopen((name+L".raw").c_str(),L"wb");
    fprintf(csv,"time,acc,id,dx,dy,x,y,w,h,edge\n");
    for(auto& f:frames){auto r=f.rect;fprintf(csv,"%.4f,%d,%d,%d,%d,%ld,%ld,%ld,%ld,%d\n",f.t-frames[0].t,f.acc,f.id,f.dx,f.dy,r.left,r.top,r.right-r.left,r.bottom-r.top,f.edge);fwrite(f.pixels.data(),4,f.pixels.size(),raw);}
    fclose(csv);fclose(raw);printf("Desktop frames: %zu, work center %d,%d\n",frames.size(),cx,cy);
    if(!MoveFileExW(L"js.json",(name+L".json").c_str(),MOVEFILE_REPLACE_EXISTING))return 6;
    return frames.empty()?7:0;
}

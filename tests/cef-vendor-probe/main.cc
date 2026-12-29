// Disposable CI only: host CEF's genuine Chrome-style browser in an app-owned full Chrome-style root HWND.
// No user profiles, external URL, sensitive data or arbitrary debugger connection.
#include <windows.h>
#include <cstdint>
#include <cstdlib>
#include <fstream>
#include <string>
#include "include/cef_app.h"
#include "include/cef_browser.h"
#include "include/cef_client.h"
#include "include/cef_sandbox_win.h"
#include "include/cef_version_info.h"

std::string Env(const char* name){
  char buffer[4096]={};
  DWORD n=GetEnvironmentVariableA(name,buffer,sizeof(buffer));
  return n>0 && n<sizeof(buffer) ? std::string(buffer,n) : std::string();
}

class WorkspaceClient final : public CefClient, public CefLifeSpanHandler {
 public:
  explicit WorkspaceClient(const std::string& markers) : markers_(markers) {}
  CefRefPtr<CefLifeSpanHandler> GetLifeSpanHandler() override {return this;}
  void OnAfterCreated(CefRefPtr<CefBrowser> browser) override {
    std::ofstream out(markers_,std::ios::app);
    out<<"CEF_BROWSER_HANDLE "<<reinterpret_cast<std::uintptr_t>(browser->GetHost()->GetWindowHandle())<<std::endl;
  }
 private:
  std::string markers_;
  IMPLEMENT_REFCOUNTING(WorkspaceClient);
};
class WorkspaceApp final : public CefApp, public CefBrowserProcessHandler {
 public:
  WorkspaceApp(std::string url,std::string markers)
    :url_(url),markers_(markers){}
  CefRefPtr<CefBrowserProcessHandler> GetBrowserProcessHandler() override{return this;}
  CefRefPtr<CefClient> GetDefaultClient() override{return client_;}
  void OnContextInitialized() override{
    CefWindowInfo info;
    info.SetAsPopup(nullptr,"Minternet Extension Workspace");
    info.runtime_style=CEF_RUNTIME_STYLE_CHROME;
    CefBrowserSettings bs;
    client_=new WorkspaceClient(markers_);
    if(!CefBrowserHost::CreateBrowser(info,client_,url_,bs,nullptr,nullptr))CefQuitMessageLoop();
  }
 private:
  std::string url_,markers_;
  CefRefPtr<WorkspaceClient> client_;
  IMPLEMENT_REFCOUNTING(WorkspaceApp);
};

CEF_BOOTSTRAP_EXPORT int RunWinMain(HINSTANCE instance,LPWSTR /*cmd*/,int /*show*/,
    void* sandbox_info,cef_version_info_t* /*version*/){
  CefMainArgs args(instance);
  int sub=CefExecuteProcess(args,nullptr,sandbox_info);
  if(sub>=0)return sub;
  if(!sandbox_info||Env("RUNNER_ENVIRONMENT")!="github-hosted")return 2;
  std::string fixture=Env("MINTERNET_CEF_FIXTURE"),profile=Env("MINTERNET_CEF_PROFILE"),markers=Env("MINTERNET_CEF_MARKERS");
  if(fixture.rfind("http://127.0.0.1:",0)!=0||profile.empty()||markers.empty())return 2;
  CefRefPtr<WorkspaceApp> app=new WorkspaceApp(fixture,markers);
  CefSettings settings;
  CefString(&settings.root_cache_path)=profile;
  CefString(&settings.cache_path)=profile+"/default";
  CefString(&settings.log_file)=markers+".cef.log";
  settings.no_sandbox=false;
  CefString(&settings.chrome_policy_id)=L"SOFTWARE\\Policies\\Somniel\\MinternetMuseVendorProbe";
  if(!CefInitialize(args,settings,app,sandbox_info))return CefGetExitCode();
  CefRunMessageLoop();
  CefShutdown();
  return 0;
}

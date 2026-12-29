// Native CEF workspace, separate from WebView2. No application RPC bridge.
#include <windows.h>
#include <shlobj.h>
#include <filesystem>
#include <string>
#include "include/cef_app.h"
#include "include/cef_browser.h"
#include "include/cef_client.h"
#include "include/cef_sandbox_win.h"
#include "include/cef_version_info.h"
namespace fs=std::filesystem;
constexpr wchar_t kFolder[]=L"Minternet-Muse-Workspace";
constexpr wchar_t kPolicy[]=L"SOFTWARE\\Policies\\Somniel\\MinternetMuseWorkspace";
constexpr auto kStore="https://chromewebstore.google.com/detail/muse-from-meta/jnakhhjmpmoohbjgfccbccfoifnmbdjd";
fs::path localRoot(){
 PWSTR p=nullptr; if(FAILED(SHGetKnownFolderPath(FOLDERID_LocalAppData,0,nullptr,&p))) return {};
 fs::path r=fs::path(p)/kFolder; CoTaskMemFree(p); return r;
}
class Client final: public CefClient,public CefLifeSpanHandler{
 int count_=0;
 public:CefRefPtr<CefLifeSpanHandler> GetLifeSpanHandler() override{return this;}
 void OnAfterCreated(CefRefPtr<CefBrowser>) override{++count_;}
 void OnBeforeClose(CefRefPtr<CefBrowser>) override{if(--count_<=0)CefQuitMessageLoop();}
 private:IMPLEMENT_REFCOUNTING(Client);
};
class App final: public CefApp,public CefBrowserProcessHandler{
 CefRefPtr<Client> client_;
 public:CefRefPtr<CefBrowserProcessHandler> GetBrowserProcessHandler() override{return this;}
 CefRefPtr<CefClient> GetDefaultClient() override{return client_;}
 void OnContextInitialized() override{
  CefWindowInfo info;info.SetAsPopup(nullptr,"Minternet Muse Workspace — separate tabs");info.runtime_style=CEF_RUNTIME_STYLE_CHROME;
  CefBrowserSettings bs;client_=new Client;
  if(!CefBrowserHost::CreateBrowser(info,client_,kStore,bs,nullptr,nullptr))CefQuitMessageLoop();
 }
 void OnBeforeCommandLineProcessing(const CefString& type,CefRefPtr<CefCommandLine> cmd) override{
  if(type.empty()){
   cmd->AppendSwitch("disable-sync");cmd->AppendSwitch("no-first-run");cmd->AppendSwitch("no-default-browser-check");
  }
 }
 private:IMPLEMENT_REFCOUNTING(App);
};
CEF_BOOTSTRAP_EXPORT int RunWinMain(HINSTANCE instance,LPWSTR /*cmd*/,int /*show*/,void* sandbox_info,cef_version_info_t* /*version*/){
 CefMainArgs args(instance);int sub=CefExecuteProcess(args,nullptr,sandbox_info);if(sub>=0)return sub;
 if(!sandbox_info)return 2;
 auto root=localRoot();if(root.empty())return 3;
 std::error_code ec;fs::create_directories(root/L"profile",ec);if(ec)return 4;
 CefSettings settings;settings.no_sandbox=false;settings.command_line_args_disabled=true;
 CefString(&settings.root_cache_path)=(root/L"profile").wstring();CefString(&settings.cache_path)=(root/L"profile"/L"default").wstring();
 CefString(&settings.chrome_policy_id)=kPolicy;settings.remote_debugging_port=0;
 CefRefPtr<App> app=new App;
 if(!CefInitialize(args,settings,app,sandbox_info))return CefGetExitCode();
 CefRunMessageLoop();CefShutdown();return 0;
}

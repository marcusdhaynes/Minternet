// Hosted CI only: genuine Chrome-style CEF native child composition proof.
// No user profile, vendor extension, browser credential or external URL.
#include <X11/Xlib.h>
#include <cstdlib>
#include <iostream>
#include <string>
#include "include/cef_app.h"
#include "include/cef_browser.h"
#include "include/cef_client.h"

class WorkspaceClient final : public CefClient, public CefLifeSpanHandler {
 public:
  CefRefPtr<CefLifeSpanHandler> GetLifeSpanHandler() override { return this; }
  void OnAfterCreated(CefRefPtr<CefBrowser> browser) override {
    auto handle=browser->GetHost()->GetWindowHandle();
    std::cout << "CEF_BROWSER_HANDLE " << static_cast<unsigned long>(handle) << std::endl;
  }
 private:
  IMPLEMENT_REFCOUNTING(WorkspaceClient);
};

class WorkspaceApp final : public CefApp, public CefBrowserProcessHandler {
 public:
  explicit WorkspaceApp(const std::string& url) : url_(url) {}
  CefRefPtr<CefBrowserProcessHandler> GetBrowserProcessHandler() override {return this;}
  CefRefPtr<CefClient> GetDefaultClient() override {return client_;}
  void OnContextInitialized() override {
    display_=XOpenDisplay(nullptr);
    if(!display_){std::cerr<<"X display not available"<<std::endl;CefQuitMessageLoop();return;}
    int screen=DefaultScreen(display_);
    Window host=XCreateSimpleWindow(display_,RootWindow(display_,screen),40,40,1200,750,0,0,0x111822);
    XStoreName(display_,host,"Minternet Extension Workspace Proof");
    Window container=XCreateSimpleWindow(display_,host,36,64,1120,650,0,0,0x111822);
    XStoreName(display_,container,"Minternet dedicated CEF child");
    XMapWindow(display_,host);
    XMapWindow(display_,container);
    XFlush(display_);
    std::cout<<"HOST_WINDOW "<<host<<" CONTAINER "<<container<<std::endl;
    CefWindowInfo window_info;
    window_info.SetAsChild(static_cast<CefWindowHandle>(container),CefRect(0,0,1120,650));
    window_info.runtime_style=CEF_RUNTIME_STYLE_CHROME;
    CefBrowserSettings browser_settings;
    client_=new WorkspaceClient();
    if(!CefBrowserHost::CreateBrowser(window_info,client_,url_,browser_settings,nullptr,nullptr)){
      std::cerr<<"CEF CreateBrowser rejected native child"<<std::endl;
      CefQuitMessageLoop();
    }
  }
 private:
  std::string url_;
  Display* display_=nullptr;
  CefRefPtr<WorkspaceClient> client_;
  IMPLEMENT_REFCOUNTING(WorkspaceApp);
};

int main(int argc,char**argv){
  XInitThreads();
  CefMainArgs args(argc,argv);
  const char* fixture=std::getenv("MINTERNET_CEF_FIXTURE");
  CefRefPtr<WorkspaceApp> app=new WorkspaceApp(fixture?fixture:"about:blank");
  int sub=CefExecuteProcess(args,app,nullptr);
  if(sub>=0)return sub;
  const char* runner=std::getenv("RUNNER_ENVIRONMENT");
  const char* profile=std::getenv("MINTERNET_CEF_PROFILE");
  if(!runner||std::string(runner)!="github-hosted"||!profile||!fixture||
      std::string(fixture).rfind("http://127.0.0.1:",0)!=0)return 2;
  CefSettings settings;
  CefString(&settings.root_cache_path)=profile;
  CefString(&settings.cache_path)=std::string(profile)+"/default";
  settings.no_sandbox=false;
  if(!CefInitialize(args,settings,app,nullptr))return 3;
  CefRunMessageLoop();
  CefShutdown();
  return 0;
}

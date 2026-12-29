// Disposable CEF Views workspace; actual extension-owned system side panel.
// This is an app-owned workspace window, not a separate external browser launch.
#include <cstdlib>
#include <iostream>
#include <string>
#include "include/cef_app.h"
#include "include/cef_browser.h"
#include "include/cef_client.h"
#include "include/views/cef_browser_view.h"
#include "include/views/cef_box_layout.h"
#include "include/views/cef_label_button.h"
#include "include/views/cef_window.h"

class WorkspaceClient final : public CefClient {
 private:
  IMPLEMENT_REFCOUNTING(WorkspaceClient);
};
class BrowserViewDelegate final : public CefBrowserViewDelegate {
 public:
  cef_runtime_style_t GetBrowserRuntimeStyle() override {return CEF_RUNTIME_STYLE_CHROME;}
  ChromeToolbarType GetChromeToolbarType(CefRefPtr<CefBrowserView>) override {return CEF_CTT_NORMAL;}
 private:
  IMPLEMENT_REFCOUNTING(BrowserViewDelegate);
};
class HeaderDelegate final : public CefButtonDelegate {
 public:
  void OnButtonPressed(CefRefPtr<CefButton>) override {}
 private:
  IMPLEMENT_REFCOUNTING(HeaderDelegate);
};
class WorkspaceWindowDelegate final : public CefWindowDelegate {
 public:
  explicit WorkspaceWindowDelegate(CefRefPtr<CefBrowserView> view):view_(view){}
  cef_runtime_style_t GetWindowRuntimeStyle() override {return CEF_RUNTIME_STYLE_CHROME;}
  CefSize GetPreferredSize(CefRefPtr<CefView>) override {return CefSize(1180,740);}
  void OnWindowCreated(CefRefPtr<CefWindow> window) override{
    CefBoxLayoutSettings settings;
    settings.horizontal=false;
    settings.cross_axis_alignment=CEF_AXIS_ALIGNMENT_STRETCH;
    auto layout=window->SetToBoxLayout(settings);
    window->SetTitle("Minternet Extension Workspace Proof");
    auto header=CefLabelButton::CreateLabelButton(new HeaderDelegate(),"Minternet - isolated extension workspace");
    header->SetEnabled(false);
    window->AddChildView(header);
    window->AddChildView(view_);
    auto toolbar=view_->GetChromeToolbar();
    if(toolbar)window->AddChildViewAt(toolbar,1);
    layout->SetFlexForView(view_,1);
    window->Show();
    window->Layout();
    const auto bounds=view_->GetBoundsInScreen();
    std::cout<<"VIEW_BOUNDS "<<bounds.x<<" "<<bounds.y<<" "<<bounds.width<<" "<<bounds.height<<std::endl;
    view_->RequestFocus();
    std::cout<<"VIEWS_WORKSPACE_READY toolbar="<<(toolbar?"true":"false")<<std::endl;
  }
 private:
  CefRefPtr<CefBrowserView> view_;
  IMPLEMENT_REFCOUNTING(WorkspaceWindowDelegate);
};
class WorkspaceApp final : public CefApp, public CefBrowserProcessHandler {
 public:
  explicit WorkspaceApp(const std::string& url):url_(url){}
  CefRefPtr<CefBrowserProcessHandler> GetBrowserProcessHandler() override{return this;}
  CefRefPtr<CefClient> GetDefaultClient() override{return client_;}
  void OnContextInitialized() override{
    client_=new WorkspaceClient();
    CefBrowserSettings bs;
    auto view=CefBrowserView::CreateBrowserView(client_,url_,bs,nullptr,nullptr,new BrowserViewDelegate());
    CefWindow::CreateTopLevelWindow(new WorkspaceWindowDelegate(view));
  }
 private:
  std::string url_;
  CefRefPtr<WorkspaceClient> client_;
  IMPLEMENT_REFCOUNTING(WorkspaceApp);
};
int main(int argc,char**argv){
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

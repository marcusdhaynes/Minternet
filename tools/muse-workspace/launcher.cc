// Existing Minternet companion protocol. No browser data API, shell, socket,
// command forwarding or profile sharing. Only launch/stop this verified engine.
#include <windows.h>
#include <shlobj.h>
#include <bcrypt.h>
#include <filesystem>
#include <iostream>
#include <string>
#include <vector>
#include <set>
#include "inventory.h"
namespace fs=std::filesystem;
static constexpr auto subdir=L"Minternet-Muse-Workspace";
static constexpr auto policy=L"SOFTWARE\\Policies\\Somniel\\MinternetMuseWorkspace";
static constexpr auto engine=L"engine-156.0.35";
struct Handles{std::vector<HANDLE> v;~Handles(){for(auto x:v)CloseHandle(x);}void clear(){for(auto x:v)CloseHandle(x);v.clear();}};
fs::path root(){
 PWSTR p=nullptr;if(FAILED(SHGetKnownFolderPath(FOLDERID_LocalAppData,0,nullptr,&p)))return{};
 fs::path result=fs::path(p)/subdir;CoTaskMemFree(p);return result;
}
bool safePath(const fs::path&p){DWORD a=GetFileAttributesW(p.c_str());return a!=INVALID_FILE_ATTRIBUTES&&!(a&FILE_ATTRIBUTE_REPARSE_POINT);}
std::string hash(HANDLE f){
 BCRYPT_ALG_HANDLE a=nullptr;BCRYPT_HASH_HANDLE h=nullptr;DWORD len=0,used=0;std::vector<unsigned char> context;unsigned char digest[32];std::string out;
 if(BCryptOpenAlgorithmProvider(&a,BCRYPT_SHA256_ALGORITHM,nullptr,0)<0)return{};
 if(BCryptGetProperty(a,BCRYPT_OBJECT_LENGTH,(PUCHAR)&len,sizeof len,&used,0)>=0){
  context.resize(len);
  if(BCryptCreateHash(a,&h,context.data(),len,nullptr,0,0)>=0){
   BYTE buffer[65536];DWORD n=0;bool ok=true;
   do{if(!ReadFile(f,buffer,sizeof buffer,&n,nullptr)){ok=false;break;}if(n&&BCryptHashData(h,buffer,n,0)<0){ok=false;break;}}while(n);
   if(ok&&BCryptFinishHash(h,digest,sizeof digest,0)>=0){static const char hex[]="0123456789abcdef";for(auto b:digest){out+=hex[b>>4];out+=hex[b&15];}}
   BCryptDestroyHash(h);
  }
 }BCryptCloseAlgorithmProvider(a,0);return out;
}
bool verify(const fs::path& p,Handles& locks){
 if(!safePath(p)||!safePath(p.parent_path()))return false;
 std::set<std::wstring> expected;for(auto&f:files)expected.insert(f.path);
 std::error_code ec;for(fs::recursive_directory_iterator it(p,ec),end;!ec&&it!=end;it.increment(ec)){
  if(!safePath(it->path()))return false;
  if(it->is_directory(ec))continue;if(ec||!it->is_regular_file(ec))return false;
  auto rel=it->path().lexically_relative(p).generic_wstring();
  if(!expected.erase(rel))return false;
 }if(ec||!expected.empty())return false;
 for(auto&f:files){
  auto path=p/f.path;HANDLE file=CreateFileW(path.c_str(),GENERIC_READ,FILE_SHARE_READ,nullptr,OPEN_EXISTING,FILE_FLAG_OPEN_REPARSE_POINT|FILE_FLAG_SEQUENTIAL_SCAN,nullptr);
  if(file==INVALID_HANDLE_VALUE)return false;locks.v.push_back(file);
  BY_HANDLE_FILE_INFORMATION info{};if(!GetFileInformationByHandle(file,&info)||(info.dwFileAttributes&FILE_ATTRIBUTE_REPARSE_POINT)||info.nNumberOfLinks!=1||hash(file)!=f.sha)return false;
 }
 return true;
}
bool setList(const std::wstring& list,const wchar_t* entry){
 HKEY key=nullptr;auto name=std::wstring(policy)+L"\\"+list;
 if(RegCreateKeyExW(HKEY_CURRENT_USER,name.c_str(),0,nullptr,0,KEY_SET_VALUE,nullptr,&key,nullptr)!=ERROR_SUCCESS)return false;
 // This app-specific policy path is reserved for this workspace, not Chrome/Edge.
 auto ret=RegSetValueExW(key,L"1",0,REG_SZ,(const BYTE*)entry,(DWORD)((wcslen(entry)+1)*sizeof(wchar_t)));RegCloseKey(key);return ret==ERROR_SUCCESS;
}
bool scopedPolicy(){
 return setList(L"NativeMessagingBlocklist",L"*")&&setList(L"ExtensionInstallBlocklist",L"*")&&setList(L"ExtensionInstallAllowlist",L"jnakhhjmpmoohbjgfccbccfoifnmbdjd");
}
struct Workspace{
 HANDLE job=nullptr,process=nullptr;DWORD pid=0;Handles filesLocked;
 bool active(){return process&&WaitForSingleObject(process,0)==WAIT_TIMEOUT;}
 void stop(){
  if(process){EnumWindows([](HWND w,LPARAM p)->BOOL{DWORD id;GetWindowThreadProcessId(w,&id);if(id==(DWORD)p)PostMessageW(w,WM_CLOSE,0,0);return TRUE;},pid);
  WaitForSingleObject(process,2500);}
  if(job){TerminateJobObject(job,0);CloseHandle(job);job=nullptr;}
  if(process){WaitForSingleObject(process,2000);CloseHandle(process);process=nullptr;}pid=0;filesLocked.clear();
 }
 ~Workspace(){stop();}
 bool start(){
  if(active())return true;stop();auto base=root();auto runtime=base/engine;
  if(base.empty()||!verify(runtime,filesLocked)||!scopedPolicy()){filesLocked.clear();return false;}
  auto profile=base/L"profile";std::error_code ec;fs::create_directories(profile,ec);if(ec||!safePath(profile)){filesLocked.clear();return false;}
  job=CreateJobObjectW(nullptr,nullptr);if(!job){stop();return false;}
  JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits{};limits.BasicLimitInformation.LimitFlags=JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
  if(!SetInformationJobObject(job,JobObjectExtendedLimitInformation,&limits,sizeof limits)){stop();return false;}
  auto exe=runtime/L"minternet_muse_workspace.exe";auto command=L"\""+exe.wstring()+L"\"";
  STARTUPINFOW si{};si.cb=sizeof si;PROCESS_INFORMATION pi{};
  if(!CreateProcessW(exe.c_str(),command.data(),nullptr,nullptr,FALSE,CREATE_SUSPENDED,nullptr,profile.c_str(),&si,&pi)){stop();return false;}
  process=pi.hProcess;pid=pi.dwProcessId;
  if(!AssignProcessToJobObject(job,process)){TerminateProcess(process,1);CloseHandle(pi.hThread);stop();return false;}
  ResumeThread(pi.hThread);CloseHandle(pi.hThread);return true;
 }
};
void state(bool running){std::cout<<"{\"ok\":true,\"state\":{\"supported\":true,\"enabled\":"<<(running?"true":"false")<<",\"ready\":"<<(running?"true":"false")<<",\"signedIn\":false,\"workspace\":true}}"<<std::endl;}
int main(int argc,char**argv){
 if(argc!=2||std::string(argv[1])!="--extension-host-v1")return 2;
 Workspace workspace;std::string s;
 while(std::getline(std::cin,s)){
  if(s=="{\"op\":\"start\"}"||s=="{\"op\":\"status\"}")state(workspace.active());
  else if(s=="{\"op\":\"connect\"}"){
   if(workspace.start())state(true);
   else std::cout<<"{\"ok\":false,\"message\":\"Install the matching verified Muse workspace component first. No automatic download or personal browser profile is used.\"}"<<std::endl;
  }else if(s=="{\"op\":\"pause\"}"||s=="{\"op\":\"disconnect\"}"){workspace.stop();state(false);}
  else std::cout<<"{\"ok\":false,\"message\":\"Unsupported workspace action\"}"<<std::endl;
 }
 return 0;
}

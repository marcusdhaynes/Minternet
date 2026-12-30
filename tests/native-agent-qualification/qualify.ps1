$ErrorActionPreference='Stop'
$root=$PSScriptRoot
$sdk=Join-Path $root 'sdk'
$env:PATH=(Join-Path $sdk 'runtimes\win-x64\native')+';'+$env:PATH
$core=Join-Path $sdk 'lib\net462\Microsoft.Web.WebView2.Core.dll'
$forms=Join-Path $sdk 'lib\net462\Microsoft.Web.WebView2.WinForms.dll'
[void][Reflection.Assembly]::LoadFrom($core)
[void][Reflection.Assembly]::LoadFrom($forms)
Add-Type -ReferencedAssemblies @('System.Windows.Forms','System.Drawing','System.Web.Extensions','System.Core',$core,$forms) -TypeDefinition @'
using System;
using System.IO;
using System.Linq;
using System.Drawing;
using System.Windows.Forms;
using System.Threading.Tasks;
using System.Web.Script.Serialization;
using System.Collections.Generic;
using Microsoft.Web.WebView2.Core;
using Microsoft.Web.WebView2.WinForms;
public class AgentQualification {
 class TestForm:Form {protected override bool ShowWithoutActivation {get{return true;}}}
 static JavaScriptSerializer j=new JavaScriptSerializer();
 static Dictionary<string,object> D(params object[] p){var d=new Dictionary<string,object>();for(int i=0;i<p.Length;i+=2)d[(string)p[i]]=p[i+1];return d;}
 static object Get(object obj,params string[] keys){foreach(string k in keys){var dict=obj as Dictionary<string,object>;if(dict==null||!dict.TryGetValue(k,out obj))return null;}return obj;}
 static object[] Arr(object obj){return obj is System.Collections.IEnumerable ? ((System.Collections.IEnumerable)obj).Cast<object>().ToArray() : new object[0];}
 static async Task<Dictionary<string,object>> C(WebView2 v,string name,Dictionary<string,object> p=null){var result=await v.CoreWebView2.CallDevToolsProtocolMethodAsync(name,j.Serialize(p??D()));return j.Deserialize<Dictionary<string,object>>(result);}
 static async Task<object> Eval(WebView2 v,string expression){return Get(await C(v,"Runtime.evaluate",D("expression",expression,"returnByValue",true)),"result","value");}
 static void Check(bool ok,string name){if(!ok)throw new Exception("FAILED: "+name);Console.WriteLine("PASS: "+name);}
 static async Task Qualify(WebView2 a,WebView2 b,string root) {
 var profile=Path.Combine(root,"synthetic-profile2");
 var env=await CoreWebView2Environment.CreateAsync(null,profile);
 await a.EnsureCoreWebView2Async(env);
 await b.EnsureCoreWebView2Async(env);
 Console.WriteLine("ENGINE: "+env.BrowserVersionString);
 a.CoreWebView2.NavigateToString("<html><body><h1>Agent qualification</h1><label for='entry'>Synthetic text</label><input id='entry' autocomplete='off'><button id='do' onclick=\"document.getElementById('result').textContent=document.getElementById('entry').value;document.getElementById('trusted').textContent=event.isTrusted\">Apply synthetic action</button><div id='result' role='status'>waiting</div><div id='trusted'>false</div><iframe title='Synthetic frame' srcdoc='<button id=inside>Frame button</button>'></iframe><div style='height:2500px'>Scroll area</div></body></html>");
 b.CoreWebView2.NavigateToString("<html><body><h1>Independent target</h1><div id='result'>untouched</div></body></html>");
 var deadline=DateTime.UtcNow.AddSeconds(25);bool ready=false;
 do{await Task.Delay(150);ready=object.Equals(await Eval(a,"!!document.querySelector('#entry')"),true);}while(!ready&&DateTime.UtcNow<deadline);
 Check(ready,"Existing system WebView2 rendered fixture");
 await C(a,"Accessibility.enable"); await Task.Delay(300); var ax=await C(a,"Accessibility.getFullAXTree"); Console.WriteLine("AX nodes: "+Arr(Get(ax,"nodes")).Length);
 Check(Arr(Get(ax,"nodes")).Any(n=>object.Equals(Get(n,"name","value"),"Apply synthetic action")),"Semantic accessible button discovery");
 Check(Arr(Get(ax,"nodes")).Any(n=>object.Equals(Get(n,"name","value"),"Synthetic text")),"Semantic accessible input discovery");
 var doc=await C(a,"DOM.getDocument",D("depth",1,"pierce",true));
 var node=Get(doc,"root","nodeId");
 var input=Get(await C(a,"DOM.querySelector",D("nodeId",node,"selector","#entry")),"nodeId");
 Check(Convert.ToInt32(input)>0,"DOM target discovery");
 await C(a,"DOM.focus",D("nodeId",input));
 await C(a,"Input.insertText",D("text","LIGHTWEIGHT-AGENT-OK"));
 var btn=Get(await C(a,"DOM.querySelector",D("nodeId",node,"selector","#do")),"nodeId");
 var quad=Arr(Get(await C(a,"DOM.getBoxModel",D("nodeId",btn)),"model","content"));
 double x=(Convert.ToDouble(quad[0])+Convert.ToDouble(quad[4]))/2,y=(Convert.ToDouble(quad[1])+Convert.ToDouble(quad[5]))/2;
 await C(a,"Input.dispatchMouseEvent",D("type","mousePressed","x",x,"y",y,"button","left","buttons",1,"clickCount",1));
 await C(a,"Input.dispatchMouseEvent",D("type","mouseReleased","x",x,"y",y,"button","left","buttons",0,"clickCount",1));
 var result=Arr(await Eval(a,"[document.querySelector('#result').textContent,document.querySelector('#trusted').textContent]"));
 Check(object.Equals(result[0],"LIGHTWEIGHT-AGENT-OK"),"Agent text and click changed actual page");
 Check(object.Equals(result[1],"true"),"Renderer received genuine trusted mouse click");
 Check(object.Equals(await Eval(b,"document.querySelector('#result').textContent"),"untouched"),"Independent WebView target unaffected");
 await C(a,"Input.dispatchMouseEvent",D("type","mouseWheel","x",350,"y",250,"deltaX",0,"deltaY",440));
 deadline=DateTime.UtcNow.AddSeconds(4);double scroll=0;do{await Task.Delay(100);scroll=Convert.ToDouble(await Eval(a,"scrollY"));}while(scroll<=0&&DateTime.UtcNow<deadline);
 Check(scroll>0,"Trusted scroll on existing renderer");
 Check(Arr(Get(await C(a,"Page.getFrameTree"),"frameTree","childFrames")).Length>0,"Frame inventory from existing renderer");
 var shot=Get(await C(a,"Page.captureScreenshot",D("format","png","fromSurface",true)),"data") as string;
 Check(shot!=null&&shot.Length>1000,"Rendered screenshot fallback without new engine");
 Check(!File.Exists(Path.Combine(profile,"DevToolsActivePort"))&&!File.Exists(Path.Combine(profile,"EBWebView","DevToolsActivePort")),"No remote debugging port created");
 Console.WriteLine("ALL NATIVE PROBE CHECKS PASSED");
 }
 public static int Run(string root) {
 int status=1;
 var f=new TestForm{ShowInTaskbar=false,StartPosition=FormStartPosition.Manual,Location=new Point(-28000,-28000),ClientSize=new Size(1100,700)};
 var a=new WebView2{Bounds=new Rectangle(0,0,550,700)};var b=new WebView2{Bounds=new Rectangle(550,0,550,700)};
 f.Controls.Add(a);f.Controls.Add(b);
 f.Shown+=async (s,e)=>{try{await Qualify(a,b,root);status=0;}catch(Exception ex){Console.WriteLine(ex.ToString());}finally{f.Close();}};
 Application.Run(f);
 f.Dispose();return status;
 }
}
'@
exit [AgentQualification]::Run($root)

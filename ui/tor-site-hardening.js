'use strict';
// Mitigation applied ONLY inside Tor website WebViews before page scripts.
// This does NOT make WebView2 fingerprint-resistant like Tor Browser.
(() => {
  const deny=()=>Promise.reject(new DOMException('Blocked in Minternet Tor mode','NotAllowedError'));
  // Prevent prototype getter/method escapes as well as ordinary instance
  // accesses. These are best-effort renderer mitigations, not Gecko parity.
  const hide=(object,name,value=undefined)=>{
    try{if(object&&name in object)Object.defineProperty(object,name,{value,configurable:false,writable:false});}catch{}
  };
  const navigatorPrototype=Object.getPrototypeOf(navigator);
  for(const name of ['RTCPeerConnection','webkitRTCPeerConnection','RTCDataChannel']){
    try{Object.defineProperty(window,name,{value:undefined,configurable:false,writable:false});}catch{}
  }
  try{const media=navigator.mediaDevices;
    if(media){
      const proto=Object.getPrototypeOf(media);
      for(const method of ['getUserMedia','getDisplayMedia','enumerateDevices','selectAudioOutput']){
        hide(proto,method,deny);
        hide(media,method,deny);
      }
    }
  }catch{}
  for(const name of ['geolocation','bluetooth','usb','serial','hid','mediaDevices','xr','credentials','wakeLock','keyboard','storageBuckets']){
    hide(navigatorPrototype,name);hide(navigator,name);
  }
  for(const name of ['share','getUserMedia','webkitGetUserMedia','mozGetUserMedia']){
    hide(navigatorPrototype,name,undefined);hide(navigator,name,undefined);
  }
  // WebTransport offers UDP/QUIC; the network flags additionally disable
  // QUIC, and browser-level permission denial is the authoritative boundary.
  for(const name of ['WebTransport','USB','Serial','HID','Bluetooth','XRSystem']){
    hide(window,name);
  }
})();

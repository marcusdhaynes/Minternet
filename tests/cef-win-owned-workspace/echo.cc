// Synthetic host: fixed request only, no filesystem or network interaction.
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <io.h>
#include <fcntl.h>
int main(){
  _setmode(_fileno(stdin),_O_BINARY);
  _setmode(_fileno(stdout),_O_BINARY);
  std::uint32_t length=0;
  if(std::fread(&length,4,1,stdin)!=1||length>128)return 1;
  char payload[129]={};
  if(std::fread(payload,1,length,stdin)!=length)return 2;
  if(std::strcmp(payload,"{\"fixture\":701}")!=0)return 3;
  const char answer[]="{\"fixture\":701}";
  std::uint32_t n=sizeof(answer)-1;
  if(std::fwrite(&n,4,1,stdout)!=1||std::fwrite(answer,1,n,stdout)!=n)return 4;
  std::fflush(stdout);return 0;
}

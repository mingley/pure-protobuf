#include <stddef.h>
#include <string.h>
#include <sys/mman.h>
/* measurement only: single-threaded size-class free lists */
typedef struct N{struct N*n;}N; static N*fl[4097]; static char*cur,*end;
void*malloc(size_t s){size_t c=(s+15)/16; if(!c)c=1; size_t*h; if(c<=4096&&fl[c]){N*p=fl[c];fl[c]=p->n;return p;}
 size_t b=c*16+16; if(b>(size_t)(end-cur)){size_t m=b>(1<<26)?b:(1<<26);cur=mmap(0,m,3,MAP_PRIVATE|MAP_ANONYMOUS,-1,0);end=cur+m;} h=(size_t*)cur;cur+=b;h[1]=c;return h+2;}
void free(void*p){if(!p)return;size_t c=((size_t*)p)[-1];if(c<=4096){N*n=p;n->n=fl[c];fl[c]=n;}}
void*calloc(size_t a,size_t b){void*p=malloc(a*b);return memset(p,0,a*b);}
void*realloc(void*p,size_t s){if(!p)return malloc(s);size_t c=((size_t*)p)[-1]*16;if(s<=c)return p;void*q=malloc(s);memcpy(q,p,c);free(p);return q;}

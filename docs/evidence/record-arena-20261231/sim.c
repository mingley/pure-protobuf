/* Simulate storage designs under an unchanged binary. MODE at compile time.
   1: thread-cached size classes for the five boxed headers only
   2: the same for the two vectors as well
   3: bump chunks for all seven, one atomic decrement per free
   4: bump chunks for all seven, plain counter (lower bound: batched release) */
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <stdatomic.h>
extern void*__libc_malloc(size_t);extern void __libc_free(void*);extern void*__libc_realloc(void*,size_t);extern void*__libc_calloc(size_t,size_t);extern void*__libc_memalign(size_t,size_t);
#define TL static __thread __attribute__((tls_model("initial-exec")))
/* pool memory is one 1 GiB virtual window so that free can recognize it */
#include <sys/mman.h>
#define WIN (1ull<<30)
static char*win,*wend;static size_t used;
static void init(void){win=mmap(0,WIN+65536,3,MAP_PRIVATE|MAP_ANONYMOUS|MAP_NORESERVE,-1,0);win=(char*)(((uintptr_t)win+65535)&~65535ull);wend=win+WIN;}
static inline int want(size_t s){return s==224||s==136||s==104||s==24||s==80
#if MODE>=2
 ||s==192||s==384
#endif
;}
#if MODE<=2
typedef struct N{struct N*n;}N;TL N*fl[64];TL char*cur,*lim;
static inline void*pool(size_t s){size_t c=(s+15)/16;N*p=fl[c];if(p){fl[c]=p->n;return p;}
 size_t b=(c+1)*16;if(cur+b>lim){if(!win)init();cur=win+atomic_fetch_add((_Atomic size_t*)&used,65536);lim=cur+65536;}
 size_t*h=(size_t*)cur;cur+=b;h[1]=c;return h+2;}
static inline void give(void*p){size_t c=((size_t*)p)[-1];((N*)p)->n=fl[c];fl[c]=p;}
#else
/* 64 KiB chunks aligned to their size, a live count at the start */
#define CH 65536
typedef struct C{_Atomic size_t live;struct C*next;}C;TL C*chunk;TL char*cur;TL C*spare;TL size_t mine;
#define BIAS (1u<<20)
static void retire(void){C*c=chunk;if(!c)return;/* give back the unused references */
 if(atomic_fetch_sub(&c->live,BIAS-mine)==BIAS-mine){c->next=spare;spare=c;}}
static inline void*pool(size_t s){size_t b=(s+15)&~15ull;if(!chunk||cur+b>(char*)chunk+CH){retire();if(spare){chunk=spare;spare=chunk->next;}else{if(!win)init();chunk=(C*)(win+atomic_fetch_add((_Atomic size_t*)&used,CH));}
 atomic_store_explicit(&chunk->live,BIAS,memory_order_relaxed);mine=0;cur=(char*)chunk+64;}
 void*p=cur;cur+=b;mine++;return p;}
static inline void give(void*p){C*c=(C*)((uintptr_t)p&~(uintptr_t)(CH-1));
#if MODE==3
 if(atomic_fetch_sub(&c->live,1)==1){
#else
 size_t l=atomic_load_explicit(&c->live,memory_order_relaxed)-1;atomic_store_explicit(&c->live,l,memory_order_relaxed);if(l==0){
#endif
 c->next=spare;spare=c;}}
#endif
void*malloc(size_t s){return want(s)?pool(s):__libc_malloc(s);}
void free(void*p){if((char*)p>=win&&(char*)p<wend&&win)give(p);else __libc_free(p);}
void*calloc(size_t a,size_t b){if(want(a*b)){void*p=pool(a*b);return memset(p,0,a*b);}return __libc_calloc(a,b);}
void*realloc(void*p,size_t n){if(win&&(char*)p>=win&&(char*)p<wend){void*q=malloc(n);memcpy(q,p,n<384?n:384);free(p);return q;}return __libc_realloc(p,n);}

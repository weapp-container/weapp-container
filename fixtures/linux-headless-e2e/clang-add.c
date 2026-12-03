/* Tiny wasm object used to prove the software interpreter runs Clang output.

   clang-18 --target=wasm32 -c -O2 -nostdlib -o clang-add.wasm clang-add.c

   This is a relocatable object (linking custom section), not a linked
   player. wasm-ld is not installed here, so it was not linked. The JS API
   still instantiates it when env.__linear_memory and
   env.__indirect_function_table are provided. It is not a Unity or Cocos
   Creator build.
*/
__attribute__((export_name("add")))
int add(int a, int b) { return a + b; }

__attribute__((export_name("store")))
void store(int *p, int v) { *p = v; }

__attribute__((export_name("load")))
int load(int *p) { return *p; }

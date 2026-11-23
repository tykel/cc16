#include <stdlib.h>
#include <stdint.h>
#include <string.h>

/* Linked last by heap_end.s (symbol `___heap_start`) */
extern uint8_t __heap_start[];

#define HEAP_STACK_GUARD 256u

typedef struct HeapBlock {
    uint16_t size; /* payload bytes (always even) */
    uint16_t is_free;
    struct HeapBlock *next;
} HeapBlock;

static HeapBlock *heap_head = NULL;
static uintptr_t heap_brk = 0;

static void heap_init(void) {
    if (heap_brk == 0) {
        heap_brk = ((uintptr_t)__heap_start + 3u) & ~3u;
    }
}

void *malloc(size_t size) {
    if (size == 0) {
        return NULL;
    }
    heap_init();
    uint16_t need = (uint16_t)((size + 1u) & ~1u);

    /* First-fit scan with optional splitting */
    HeapBlock *prev = NULL;
    HeapBlock *cur = heap_head;
    while (cur != NULL) {
        if (cur->is_free && cur->size >= need) {
            if (cur->size >= need + sizeof(HeapBlock) + 4u) {
                HeapBlock *rem = (HeapBlock *)((uint8_t *)(cur + 1) + need);
                rem->size = cur->size - need - (uint16_t)sizeof(HeapBlock);
                rem->is_free = 1;
                rem->next = cur->next;
                cur->size = need;
                cur->next = rem;
            }
            cur->is_free = 0;
            return (void *)(cur + 1);
        }
        prev = cur;
        cur = cur->next;
    }

    /* Extend heap upward, checking against current software stack pointer (RF) */
    uint16_t total = (uint16_t)sizeof(HeapBlock) + need;
    uintptr_t sp = (uintptr_t)__c16_stack_ptr();
    if (heap_brk + total < heap_brk || sp <= HEAP_STACK_GUARD || heap_brk + total > sp - HEAP_STACK_GUARD) {
        return NULL;
    }

    HeapBlock *blk = (HeapBlock *)heap_brk;
    heap_brk += total;
    blk->size = need;
    blk->is_free = 0;
    blk->next = NULL;
    if (prev != NULL) {
        prev->next = blk;
    } else {
        heap_head = blk;
    }
    return (void *)(blk + 1);
}

void free(void *ptr) {
    if (ptr == NULL) {
        return;
    }
    HeapBlock *blk = ((HeapBlock *)ptr) - 1;
    blk->is_free = 1;

    /* Coalesce adjacent free blocks */
    HeapBlock *cur = heap_head;
    while (cur != NULL && cur->next != NULL) {
        if (cur->is_free && cur->next->is_free) {
            cur->size = cur->size + (uint16_t)sizeof(HeapBlock) + cur->next->size;
            cur->next = cur->next->next;
        } else {
            cur = cur->next;
        }
    }
}

void *calloc(size_t nmemb, size_t size) {
    size_t total = nmemb * size;
    if (nmemb != 0 && total / nmemb != size) {
        return NULL;
    }
    void *p = malloc(total);
    if (p != NULL) {
        memset(p, 0, total);
    }
    return p;
}

void *realloc(void *ptr, size_t size) {
    if (ptr == NULL) {
        return malloc(size);
    }
    if (size == 0) {
        free(ptr);
        return NULL;
    }
    HeapBlock *blk = ((HeapBlock *)ptr) - 1;
    if (blk->size >= size) {
        return ptr;
    }
    void *np = malloc(size);
    if (np != NULL) {
        memcpy(np, ptr, blk->size);
        free(ptr);
    }
    return np;
}

<script lang="ts">
  import * as Tabs from '@profidev/pleiades/components/ui/tabs';
  import * as Card from '@profidev/pleiades/components/ui/card';
  import { Button } from '@profidev/pleiades/components/ui/button';
  import { Skeleton } from '@profidev/pleiades/components/ui/skeleton';
  import { DateTime as D } from '@profidev/pleiades/util/time.svelte';
  import type { ApodInfo } from '#lib/client/index.ts';
  import { apodImageUrl } from '#lib/permissions.svelte.js';
  import { goto } from '$app/navigation';
  import { cn } from '@profidev/pleiades/utils';

  const { data } = $props();

  let info: ApodInfo | undefined | null = $state();
  let imageLoaded = $state(false);
  let date = $derived(
    info ? new Date(info.date).toISOString().split('T')[0] : undefined
  );

  $effect(() => {
    data.apodInfo.then((res) => {
      info = res;
    });
  });
</script>

<Tabs.Root
  value="random"
  class="max-h-screen grow p-4"
  onValueChange={(value) => {
    goto(
      value === 'library'
        ? '/apod/list'
        : `/apod/${new Date().toISOString().split('T')[0]}`
    );
  }}
>
  <Tabs.List class="ml-10 w-fit md:ml-0">
    <Tabs.Trigger value="today">Today</Tabs.Trigger>
    <Tabs.Trigger value="random">Random</Tabs.Trigger>
    <Tabs.Trigger value="library">Library</Tabs.Trigger>
  </Tabs.List>
  <Tabs.Content value="random" class="min-h-0 grow">
    <Card.Root class="flex h-full flex-col">
      <Card.Header>
        {#if info}
          {info.title}
        {:else if info !== null}
          <Skeleton class="h-5 w-52" />
        {/if}
      </Card.Header>
      <Card.Content class="flex min-h-0 flex-1 flex-col">
        {#if info === null}
          <div class="flex min-h-0 flex-1 items-center justify-center">
            <p>No APODs selected</p>
          </div>
        {:else}
          {#if info}
            <img
              class={cn(
                'min-h-0 flex-1 rounded object-contain',
                !imageLoaded && 'hidden'
              )}
              src={`${apodImageUrl}?date=${date}`}
              alt="Apod"
              onload={() => (imageLoaded = true)}
            />
          {/if}
          {#if !imageLoaded}
            <div class="min-h-0 flex-1">
              <div class="flex h-full w-full items-center justify-center">
                <Skeleton
                  class="aspect-video h-auto max-h-full w-full max-w-full"
                />
              </div>
            </div>
          {/if}
        {/if}
        {#if info}
          <div class="mt-6 flex flex-row items-center">
            <div>
              <p class="text-muted-foreground">by {info.user.name}</p>
              <p class="text-muted-foreground">
                on
                {D.DateTime?.fromISO(info.date.toString()).toLocaleString(
                  D.DateTime.DATE_MED,
                  { locale: navigator.language }
                )}
              </p>
            </div>
            <Button class="ml-auto" href={`/apod/${date}`}>Open</Button>
          </div>
        {/if}
      </Card.Content>
    </Card.Root>
  </Tabs.Content>
</Tabs.Root>

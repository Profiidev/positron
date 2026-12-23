<script lang="ts">
  import * as Card from '@profidev/pleiades/components/ui/card';
  import { Button } from '@profidev/pleiades/components/ui/button';
  import { Skeleton } from '@profidev/pleiades/components/ui/skeleton';
  import { cn } from '@profidev/pleiades/utils';
  import Plus from '@lucide/svelte/icons/plus';
  import ShieldAlert from '@lucide/svelte/icons/shield-alert';
  import type {
    ApodInfo,
    NoteInfo,
    PasskeyInfo,
    SessionInfo,
    UserInfo
  } from '#lib/client/index.ts';
  import { apodImageUrl } from '#lib/permissions.svelte.ts';
  import {
    formatRelativePast,
    otherSessionCount
  } from '#routes/account/sessions/session-utils.ts';

  const LIST_SIZE = 3;

  const { data } = $props();

  let user: UserInfo | undefined = $state();
  let notes: NoteInfo[] | undefined = $state();
  let sessions: SessionInfo[] | undefined = $state();
  let passkeys: PasskeyInfo[] | undefined = $state();
  let apod: ApodInfo | undefined = $state();
  let apodResolved = $state(false);
  let imageLoaded = $state(false);

  $effect(() => {
    data.user.then((u) => (user = u));
  });
  $effect(() => {
    data.notes.then((n) => (notes = n));
  });
  $effect(() => {
    data.sessions.then((s) => (sessions = s));
  });
  $effect(() => {
    data.passkeys.then((p) => (passkeys = p));
  });
  $effect(() => {
    data.apod.then((a) => {
      apod = a;
      apodResolved = true;
    });
  });

  const byUpdated = (a: NoteInfo, b: NoteInfo) =>
    b.last_updated.localeCompare(a.last_updated);
  const recentNotes = $derived(
    notes
      ?.filter((n) => n.is_owner)
      .toSorted(byUpdated)
      .slice(0, LIST_SIZE)
  );
  const sharedNotes = $derived(
    notes
      ?.filter((n) => !n.is_owner)
      .toSorted(byUpdated)
      .slice(0, LIST_SIZE)
  );

  const lastLogin = $derived(
    sessions
      ?.filter((s) => !s.current)
      // SDK has no response transformers: dates arrive as ISO strings.
      .map((s) => new Date(s.last_used_at))
      .toSorted((a, b) => b.getTime() - a.getTime())[0]
  );

  const apodDate = $derived(
    apod ? new Date(apod.date).toISOString().split('T')[0] : undefined
  );

  const today = new Date().toLocaleDateString(undefined, {
    dateStyle: 'full'
  });
</script>

{#snippet noteList(
  list: NoteInfo[] | undefined,
  empty: string,
  shared: boolean
)}
  {#if list}
    <ul class="flex flex-col gap-1">
      {#each list as note (note.id)}
        <li>
          <a
            href="/notes/{note.id}"
            class="hover:bg-muted/50 block rounded-md p-2 transition-colors"
          >
            <div class="flex items-baseline gap-2">
              <span class="truncate font-medium">{note.title}</span>
              {#if note.last_updated}
                <span class="text-muted-foreground ml-auto shrink-0 text-xs">
                  {formatRelativePast(new Date(note.last_updated))}
                </span>
              {/if}
            </div>
            <p class="text-muted-foreground line-clamp-1 text-sm">
              {shared ? `by ${note.owner.name} · ` : ''}{note.preview ||
                'No content yet'}
            </p>
          </a>
        </li>
      {:else}
        <li class="text-muted-foreground p-2 text-sm">{empty}</li>
      {/each}
    </ul>
  {:else}
    <div class="flex flex-col gap-3 p-2">
      {#each Array(LIST_SIZE) as _, index (index)}
        <Skeleton class="h-10 w-full" />
      {/each}
    </div>
  {/if}
{/snippet}

<div class="flex flex-col gap-4 overflow-y-auto p-4">
  <div class="ml-7 md:m-0">
    {#if user}
      <h3 class="text-xl font-medium">Welcome back, {user.name}</h3>
    {:else}
      <Skeleton class="h-7 w-64" />
    {/if}
    <p class="text-muted-foreground text-sm">{today}</p>
  </div>

  <div class="grid gap-4 md:grid-cols-2">
    <Card.Root>
      <Card.Header>
        <Card.Title>Recent notes</Card.Title>
        <Card.Action class="flex items-center gap-2">
          <Button size="sm" variant="link" class="px-0" href="/notes">
            View all
          </Button>
          <Button size="sm" variant="outline" href="/notes/create">
            <Plus />
            New
          </Button>
        </Card.Action>
      </Card.Header>
      <Card.Content>
        {@render noteList(recentNotes, 'No notes yet', false)}
      </Card.Content>
    </Card.Root>

    {#if apod || !apodResolved}
      <Card.Root class="md:row-span-2">
        <Card.Header>
          <Card.Title>Picture of the day</Card.Title>
          {#if apod}
            <Card.Description>{apod.title}</Card.Description>
          {:else}
            <Skeleton class="h-4 w-40" />
          {/if}
        </Card.Header>
        <Card.Content class="flex min-h-0 flex-1 flex-col">
          {#if apod}
            <a href="/apod/{apodDate}" class="flex min-h-0 flex-1">
              <img
                class={cn(
                  'max-h-[28rem] min-h-0 w-full flex-1 rounded object-cover',
                  !imageLoaded && 'hidden'
                )}
                src="{apodImageUrl}?date={apodDate}"
                alt={apod.title}
                onload={() => (imageLoaded = true)}
              />
            </a>
          {/if}
          {#if !imageLoaded}
            <Skeleton class="aspect-video w-full" />
          {/if}
        </Card.Content>
      </Card.Root>
    {/if}

    <Card.Root>
      <Card.Header>
        <Card.Title>Notes shared with me</Card.Title>
      </Card.Header>
      <Card.Content>
        {@render noteList(sharedNotes, 'No notes shared with you yet', true)}
      </Card.Content>
    </Card.Root>

    <Card.Root>
      <Card.Header>
        <Card.Title>Security</Card.Title>
        <Card.Action>
          <Button
            size="sm"
            variant="link"
            class="px-0"
            href="/account/sessions"
          >
            Sessions
          </Button>
        </Card.Action>
      </Card.Header>
      <Card.Content class="flex flex-col gap-3">
        {#if sessions && passkeys && user}
          <dl class="grid grid-cols-2 gap-2 text-sm">
            <dt class="text-muted-foreground">Active sessions</dt>
            <dd>{sessions.length}</dd>
            <dt class="text-muted-foreground">Last login elsewhere</dt>
            <dd>
              {lastLogin ? formatRelativePast(lastLogin) : 'None'}
              {#if otherSessionCount(sessions) > 0}
                <span class="text-muted-foreground">
                  ({otherSessionCount(sessions)} other)
                </span>
              {/if}
            </dd>
          </dl>
          {#if passkeys.length === 0 || !user.totp_enabled}
            <a
              href="/account/auth"
              class="flex items-start gap-2 rounded-md border border-amber-500/50 p-3 text-sm hover:bg-amber-500/10"
            >
              <ShieldAlert class="mt-0.5 size-4 shrink-0 text-amber-500" />
              <span>
                {#if passkeys.length === 0 && !user.totp_enabled}
                  Add a passkey or enable 2FA to secure your account.
                {:else if passkeys.length === 0}
                  Add a passkey for faster, phishing-resistant login.
                {:else}
                  Enable 2FA for extra protection.
                {/if}
              </span>
            </a>
          {/if}
        {:else}
          <Skeleton class="h-16 w-full" />
        {/if}
      </Card.Content>
    </Card.Root>
  </div>
</div>

import { expect } from '@playwright/test';
import { test } from '#test_helpers/e2e-fixture.ts';
import { setupSession } from '#test_helpers/session.ts';
import {
  expectNoHorizontalOverflow,
  gotoReady,
  openSidebar
} from '#test_helpers/layout.ts';

test.beforeEach(async ({ context }) => {
  await setupSession(context);
});

test('overview page renders inside the app shell', async ({ page }) => {
  await gotoReady(page, '/');

  await expect(
    page.getByRole('heading', { name: 'Welcome back, Ada Admin' })
  ).toBeVisible();
  await expectNoHorizontalOverflow(page);
});

test('overview shows recent and shared notes', async ({ page }) => {
  await gotoReady(page, '/');
  const main = page.getByRole('main');

  await expect(
    main.getByRole('link', { name: /My First Note/ })
  ).toHaveAttribute('href', '/notes/note-1');
  await expect(main.getByRole('link', { name: /Team Plan/ })).toHaveAttribute(
    'href',
    '/notes/note-shared'
  );
  await expect(main.getByText(/by Cara User/)).toBeVisible();
});

test('overview shows the daily apod and security info', async ({ page }) => {
  await gotoReady(page, '/');
  const main = page.getByRole('main');

  await expect(main.getByText('Picture of the day')).toBeVisible();
  await expect(main.getByText('Spiral Galaxy')).toBeVisible();
  await expect(main.locator('a[href="/apod/2024-01-02"]')).toBeAttached();

  await expect(main.getByText('Active sessions')).toBeVisible();
  // The mock admin has a passkey but TOTP disabled.
  await expect(
    main.getByText('Enable 2FA for extra protection.')
  ).toBeVisible();
});

test('overview empty state', async ({ context, page }) => {
  await setupSession(context, 'empty');
  await gotoReady(page, '/');
  const main = page.getByRole('main');

  await expect(main.getByText('No notes yet')).toBeVisible();
  await expect(main.getByText('No notes shared with you yet')).toBeVisible();
  // Daily random apod answers 410 in the empty scenario: card hidden.
  await expect(main.getByText('Picture of the day')).toHaveCount(0);
  await expect(
    main.getByText('Add a passkey or enable 2FA to secure your account.')
  ).toBeVisible();
});

test('sidebar wires up the navigation targets', async ({ page }) => {
  await gotoReady(page, '/');
  await openSidebar(page);

  for (const href of [
    '/notes',
    '/apod',
    '/oauth-client',
    '/oauth-scope',
    '/oauth-policy',
    '/users',
    '/groups',
    '/settings'
  ]) {
    // oxlint-disable-next-line no-await-in-loop
    await expect(page.locator(`a[href="${href}"]`).first()).toBeAttached();
  }
});

test('navigating to notes from the sidebar works', async ({ page }) => {
  await gotoReady(page, '/');
  await openSidebar(page);
  // Scope to the sidebar: the page body also links to /notes ("View all").
  await page
    .locator('[data-sidebar="sidebar"] a[href="/notes"]')
    .first()
    .click();

  await expect(page).toHaveURL(/\/notes/);
  await expect(page.getByRole('heading', { name: 'Notes' })).toBeVisible();
});

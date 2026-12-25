<script lang="ts">
  import { resolve } from '$app/paths';
  import { goto } from '$app/navigation';
  import Icon, { type IconName } from './Icon.svelte';
  import Menu from './Menu.svelte';
  import MenuItem from './MenuItem.svelte';
  import ProfileAvatar from './ProfileAvatar.svelte';
  import LanguageLabel from './LanguageLabel.svelte';
  import { session, logout } from '../auth/session';
  import { t, locale, localeOptions, setLocale, type TranslationKey } from '../i18n';
  import { themeMode, setTheme, type ThemeMode } from '../theme';

  let menu = $state<Menu>();
  let expanded = $state(false);
  let busy = $state(false);
  let error = $state('');

  const user = $derived($session?.user);
  const displayName = $derived(user?.displayName || user?.login || $t('user'));
  const administrator = $derived(user?.role === 'administrator');
  const themes: { mode: ThemeMode; icon: IconName; label: TranslationKey }[] = [
    { mode: 'system', icon: 'monitor', label: 'theme_system' },
    { mode: 'light', icon: 'sun', label: 'theme_light' },
    { mode: 'dark', icon: 'moon', label: 'theme_dark' }
  ];

  async function signOut() {
    if (!$session || busy) return;
    busy = true;
    error = '';
    try {
      await logout($session);
      menu?.hide();
      await goto(resolve('login/'), { replaceState: true });
    } catch (failure) {
      error = failure instanceof Error ? failure.message : $t('sign_out_failed_try_again');
    } finally {
      busy = false;
    }
  }
</script>

<div class="profile-access">
  <button
    type="button"
    class="profile-trigger"
    aria-label={$t('profile_menu')}
    aria-haspopup="menu"
    aria-expanded={expanded}
    aria-controls="profile-menu"
    onclick={event => menu?.toggle(event.currentTarget)}
  >
    <ProfileAvatar />
    <span class="profile-caption">{displayName}</span>
    <span class={["profile-chevron", { expanded }]}><Icon name="chevron-down" size={14} /></span>
  </button>

  <Menu bind:this={menu} bind:open={expanded} id="profile-menu" label={$t('profile_menu')} title={null} width={296}>
    <div class="who">
      <ProfileAvatar size={44} />
      <div>
        <strong>{displayName}</strong>
        <p>{#if displayName !== user?.login}{user?.login} · {/if}{administrator ? $t('administrator') : $t('user')}</p>
      </div>
    </div>
    <hr />
    <MenuItem icon="settings" href={resolve('settings/')}>{$t('profile_settings')}</MenuItem>
    {#if administrator}<MenuItem icon="dashboard" href={resolve('admin/libraries/#overview')}>{$t('admin_dashboard')}</MenuItem>{/if}
    <MenuItem icon="swap" href={resolve('accounts/')}>{$t('accounts_switch')}</MenuItem>
    <hr />
    <div class="setting" role="group" aria-label={$t('theme')}>
      <span>{$t('theme_short')}</span>
      <div class="choices">
        {#each themes as item (item.mode)}
          <button type="button" role="menuitemradio" tabindex="-1" aria-checked={$themeMode === item.mode} aria-label={$t(item.label)} title={$t(item.label)} onclick={() => setTheme(item.mode)}><Icon name={item.icon} size={17} /></button>
        {/each}
      </div>
    </div>
    <div class="setting" role="group" aria-label={$t('language')}>
      <span>{$t('language_short')}</span>
      <div class="choices">
        {#each localeOptions as option (option.code)}
          {@const name = $t(option.code === 'fr' ? 'language_fr' : 'language_en')}
          <button type="button" role="menuitemradio" tabindex="-1" aria-checked={$locale === option.code} aria-label={name} title={name} onclick={() => setLocale(option.code)}><LanguageLabel language={option.code} flagOnly /></button>
        {/each}
      </div>
    </div>
    <hr />
    <MenuItem icon="logout" stay disabled={busy} onclick={signOut}>{busy ? $t('loading') : $t('logout')}</MenuItem>
    {#if error}<p class="error" role="alert">{error}</p>{/if}
  </Menu>
</div>

<style>
  .profile-access { margin-left: auto; flex-shrink: 0; }
  .profile-trigger {
    display: flex; align-items: center; gap: 10px; min-height: 44px; padding: 5px 12px 5px 5px;
    border: 0; border-radius: var(--r-pill); background: var(--pn); color: var(--tx); font: inherit; cursor: pointer;
    transition: background-color var(--t-fast) ease, transform var(--t-fast) var(--ease);
  }
  .profile-trigger:hover, .profile-trigger[aria-expanded='true'] { background: var(--pn-2); }
  .profile-trigger:active { transform: scale(0.98); }
  .profile-trigger:focus-visible { outline: 2px solid var(--ac); outline-offset: 3px; }
  .profile-caption { max-width: 150px; overflow: hidden; font-size: 14px; font-weight: 600; text-overflow: ellipsis; white-space: nowrap; }
  .profile-chevron { display: inline-flex; color: var(--mu); transition: transform var(--t-med) var(--ease); }
  .profile-chevron.expanded { transform: rotate(180deg); }

  .who { display: flex; align-items: center; gap: 12px; padding: 10px 12px; }
  .who > div { min-width: 0; }
  strong { display: block; overflow: hidden; font-size: 16px; font-weight: 800; letter-spacing: -0.01em; line-height: 1.3; text-overflow: ellipsis; white-space: nowrap; }
  .who p { margin: 2px 0 0; overflow: hidden; color: var(--mu); font-size: 13px; text-overflow: ellipsis; white-space: nowrap; }

  .setting { display: flex; align-items: center; justify-content: space-between; gap: 12px; min-height: 48px; padding: 0 6px 0 12px; font-weight: 600; }
  .choices { display: inline-flex; gap: 2px; padding: 3px; border-radius: var(--r-sm); background: var(--pn); }
  .choices button { display: grid; place-items: center; width: 42px; height: 34px; min-height: 34px; padding: 0; border: 0; border-radius: var(--radius-sm); background: none; color: var(--mu); }
  .choices button:hover { color: var(--tx); }
  .choices button[aria-checked='true'] { background: var(--btn); color: var(--btn-tx); }
  .choices button:focus-visible { outline: 2px solid var(--ac); outline-offset: 2px; }
  .error { margin: 4px 0 0; padding: 8px 12px; border-radius: var(--radius-sm); background: var(--err-soft); color: var(--err); font-size: 13px; font-weight: 600; line-height: 1.5; }

  @media (max-width: 1100px) { .profile-caption { display: none; } .profile-trigger { padding-right: 10px; } }
  @media (max-width: 760px) {
    .profile-trigger { padding-right: 8px; }
    .who { padding-top: 0; }
    .setting { min-height: 56px; font-size: 16px; }
    .choices button { width: 52px; height: 44px; }
  }
</style>

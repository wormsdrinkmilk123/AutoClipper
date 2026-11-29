'use strict';

const api = window.autoClipper;
const element = (id) => document.getElementById(id);
const ui = {
  open: element('open-video'),
  browse: element('browse-video'),
  source: element('source-meta'),
  dropZone: element('drop-zone'),
  dropOverlay: element('drop-overlay'),
  emptyPreview: element('empty-preview'),
  frame: element('video-frame'),
  video: element('video-preview'),
  previewError: element('preview-error'),
  playbackTime: element('playback-time'),
  jumpStart: element('jump-start'),
  jumpEnd: element('jump-end'),
  play: element('play-pause'),
  mute: element('mute-video'),
  start: element('in-time'),
  end: element('out-time'),
  length: element('clip-length'),
  ratios: element('ratio-field'),
  suggest: element('suggest-clips'),
  suggestionNote: element('suggestion-note'),
  suggestionProgress: element('suggestion-progress'),
  suggestions: element('suggestions'),
  tracks: element('tracks'),
  tickLabels: element('tick-labels'),
  emptyTrack: element('empty-track-label'),
  rangeTrack: element('range-track'),
  selection: element('selection'),
  playhead: element('playhead'),
  trimIn: element('trim-in'),
  trimOut: element('trim-out'),
  scrubber: element('scrubber'),
  export: element('export-clip'),
  exportPanel: element('export-panel'),
  exportProgress: element('export-progress'),
  exportPercentage: element('export-percentage'),
  cancelExport: element('cancel-export'),
  notification: element('notification'),
  notificationIcon: element('notification-icon'),
  notificationMessage: element('notification-message'),
  dismissNotification: element('dismiss-notification'),
  openProjects: element('open-projects'),
  projectTitle: element('project-title'),
  projectStatus: element('project-status'),
  saveProject: element('save-project'),
  projectsDialog: element('projects-dialog'),
  projectsEmpty: element('projects-empty'),
  projectList: element('project-list'),
  newProject: element('new-project'),
  projectNameDialog: element('project-name-dialog'),
  projectNameTitle: element('project-name-title'),
  projectName: element('project-name'),
  projectNameError: element('project-name-error'),
  discardDialog: element('discard-dialog'),
  discardDescription: element('discard-description'),
  openLink: element('open-link'),
  linkDialog: element('link-dialog'),
  linkForm: element('link-form'),
  sourceLink: element('source-link'),
  linkMode: element('link-mode'),
  linkDurationField: element('link-duration-field'),
  linkDuration: element('link-duration'),
  linkPermission: element('link-permission'),
  linkError: element('link-error'),
  linkProgressArea: element('link-progress-area'),
  linkProgress: element('link-progress'),
  linkProgressText: element('link-progress-text'),
  closeLink: element('close-link'),
  cancelLink: element('cancel-link'),
  submitLink: element('submit-link'),
  subtitleSourceHint: element('subtitle-source-hint'),
  subtitleControls: element('subtitle-controls'),
  subtitlePreview: element('subtitle-preview'),
  subtitleCount: element('subtitle-count'),
  addSubtitle: element('add-subtitle'),
  importSubtitles: element('import-subtitles'),
  exportSubtitles: element('export-subtitles'),
  burnSubtitles: element('burn-subtitles'),
  cueEditor: element('cue-editor'),
  cueStart: element('cue-start'),
  cueEnd: element('cue-end'),
  cueText: element('cue-text'),
  cueError: element('cue-error'),
  cueList: element('cue-list'),
  showMoreCues: element('show-more-cues'),
  openTranscript: element('open-transcript'),
  transcriptDialog: element('transcript-dialog'),
  transcriptForm: element('transcript-form'),
  transcriptText: element('transcript-text'),
  transcriptProgress: element('transcript-progress'),
  transcriptError: element('transcript-error'),
  closeTranscript: element('close-transcript'),
  submitTranscript: element('submit-transcript'),
  policyDialog: element('policy-dialog'),
  policyTitle: element('policy-title'),
  policyBody: element('policy-body'),
};

const clip = {
  source: null,
  start: 0,
  end: 0,
  playhead: 0,
  aspect: 'original',
  cues: [],
  burnSubtitles: false,
  previewReady: false,
  operation: null,
  cancellationRequested: false,
};

const project = { current: null, dirty: false, sourceMissing: false };
const cuePageSize = 60;
const maxCueCount = 2_000;
let shownCueCount = cuePageSize;
let editingCue = null;
let namingProject = false;
let confirmingProjectChange = false;

let dragDepth = 0;
let playbackFrame = 0;

function clamp(value, min, max) {
  return Math.min(max, Math.max(min, value));
}

function formatTime(seconds, precision = 3) {
  const milliseconds = Math.round(Math.max(0, seconds) * 1000);
  const hours = Math.floor(milliseconds / 3600000);
  const minutes = Math.floor(milliseconds / 60000) % 60;
  const remainingSeconds = Math.floor(milliseconds / 1000) % 60;
  const time = [minutes, remainingSeconds].map((part) => String(part).padStart(2, '0')).join(':');
  const fraction = precision ? `.${String(milliseconds % 1000).padStart(3, '0').slice(0, precision)}` : '';
  return `${hours ? `${hours}:` : ''}${time}${fraction}`;
}

function parseTime(value) {
  const parts = value.trim().split(':');
  if (parts.length > 3 || !/^\d+(\.\d+)?$/.test(parts.at(-1))) return NaN;
  if (parts.slice(0, -1).some((part) => !/^\d+$/.test(part))) return NaN;
  const numbers = parts.map(Number);
  if (numbers.slice(1).some((part) => part >= 60)) return NaN;
  return numbers.reduce((total, part) => total * 60 + part, 0);
}

function minimumLength() {
  return Math.min(clip.source.duration, 0.1);
}

function positionPercent(seconds) {
  return clip.source ? (100 * seconds) / clip.source.duration : 0;
}

function updateAvailability() {
  const loaded = Boolean(clip.source);
  const busy = Boolean(clip.operation);
  const draft = !ui.cueEditor.hidden;
  const editLocked = busy && clip.operation !== 'suggesting';
  const canCancelSuggestion = clip.operation === 'suggesting' && api?.cancelSuggestions;
  ui.open.disabled = ui.browse.disabled = busy || draft;
  ui.openLink.disabled = busy || draft || !api?.importUrl;
  ui.openProjects.disabled = busy || draft || !api?.listProjects;
  ui.saveProject.disabled = busy || draft || !api?.saveProject || (!loaded && !project.current);
  ui.export.disabled = !loaded || busy || draft;
  ui.start.disabled = ui.end.disabled = ui.ratios.disabled = !loaded || editLocked;
  ui.trimIn.disabled = ui.trimOut.disabled = !loaded || editLocked;
  ui.jumpStart.disabled = ui.jumpEnd.disabled = ui.scrubber.disabled = !loaded || clip.operation === 'opening';
  ui.play.disabled = !clip.previewReady || clip.operation === 'opening';
  ui.mute.disabled = ui.play.disabled || clip.source?.hasAudio === false;
  ui.suggest.disabled = canCancelSuggestion
    ? clip.cancellationRequested
    : !loaded || !clip.source.hasAudio || busy;
  ui.cancelExport.disabled = clip.cancellationRequested;
  ui.subtitleSourceHint.hidden = loaded;
  ui.subtitleControls.disabled = !loaded || busy;
  ui.addSubtitle.disabled = ui.importSubtitles.disabled = ui.openTranscript.disabled = draft;
  ui.exportSubtitles.disabled = draft || !clip.cues.some(({ start, end }) => start < clip.end && end > clip.start);
  ui.burnSubtitles.disabled = draft || clip.cues.length === 0;
  ui.newProject.disabled = busy;
  element('close-projects').disabled = busy;
  for (const button of ui.projectList.querySelectorAll('button')) button.disabled = busy;
  for (const button of ui.cueList.querySelectorAll('button:not(.cue-line)')) button.disabled = draft;
  for (const button of ui.suggestions.querySelectorAll('button')) button.disabled = busy;
}

function notify(message, kind = 'info') {
  ui.notification.hidden = false;
  const icons = { success: '#icon-check', error: '#icon-close', info: '#icon-film' };
  ui.notificationIcon.setAttribute('href', icons[kind]);
  ui.notificationMessage.textContent = message;
}

function dismissNotification() {
  ui.notification.hidden = true;
  ui.notificationMessage.textContent = '';
}

function errorMessage(error, fallback) {
  const message = typeof error === 'string' ? error.trim()
    : error?.message?.replace(/^Error invoking remote method '[^']+': (?:Error: )?/, '').trim();
  return message || fallback;
}

function setFieldError(field, message = '') {
  field.textContent = message;
  field.hidden = !message;
}

function updateTimeline() {
  ui.playbackTime.textContent = formatTime(clip.playhead);
  ui.scrubber.value = String(clip.playhead);
  ui.scrubber.setAttribute('aria-valuetext', formatTime(clip.playhead));
  ui.playhead.style.left = `${positionPercent(clip.playhead)}%`;
  updateSubtitlePreview();
}

function updateTrim() {
  ui.start.value = formatTime(clip.start);
  ui.end.value = formatTime(clip.end);
  ui.length.value = formatTime(clip.end - clip.start);
  if (!clip.source) return;

  const minLength = minimumLength();
  ui.selection.style.left = `${positionPercent(clip.start)}%`;
  ui.selection.style.width = `${positionPercent(clip.end - clip.start)}%`;
  ui.trimIn.style.left = `${positionPercent(clip.start)}%`;
  ui.trimOut.style.left = `${positionPercent(clip.end)}%`;

  ui.trimIn.setAttribute('aria-valuemax', String(clip.end - minLength));
  ui.trimOut.setAttribute('aria-valuemin', String(clip.start + minLength));
  ui.trimOut.setAttribute('aria-valuemax', String(clip.source.duration));
  ui.trimIn.setAttribute('aria-valuenow', String(clip.start));
  ui.trimOut.setAttribute('aria-valuenow', String(clip.end));
  ui.trimIn.setAttribute('aria-valuetext', formatTime(clip.start));
  ui.trimOut.setAttribute('aria-valuetext', formatTime(clip.end));

  for (const button of ui.suggestions.querySelectorAll('button')) {
    const selected = Number(button.dataset.start) === clip.start && Number(button.dataset.end) === clip.end;
    button.setAttribute('aria-pressed', String(selected));
  }
}

function setTrimEdge(edge, value, seek = true) {
  if (!clip.source || ui.start.disabled) return;
  const minLength = minimumLength();
  const previous = clip[edge];
  if (edge === 'start') {
    clip.start = clamp(value, 0, Math.max(0, clip.end - minLength));
  } else {
    clip.end = clamp(value, Math.min(clip.source.duration, clip.start + minLength), clip.source.duration);
  }
  if (previous !== clip[edge]) markProjectDirty();
  updateTrim();
  updateAvailability();
  if (seek) seekTo(clip[edge]);
}

function seekTo(seconds, pause = true) {
  if (!clip.source) return;

  clip.playhead = clamp(seconds, 0, clip.source.duration);
  if (clip.previewReady) {
    if (pause) ui.video.pause();
    ui.video.currentTime = Math.min(clip.playhead, ui.video.duration);
  }
  updateTimeline();
}

function fitPreview() {
  if (!clip.source || !clip.previewReady) return;
  const boxStyles = getComputedStyle(ui.dropZone);
  const maxWidth = ui.dropZone.clientWidth - parseFloat(boxStyles.paddingLeft) - parseFloat(boxStyles.paddingRight);
  const maxHeight = ui.dropZone.clientHeight - parseFloat(boxStyles.paddingTop) - parseFloat(boxStyles.paddingBottom);
  const ratio = { vertical: 9 / 16, square: 1 }[clip.aspect] || ui.video.videoWidth / ui.video.videoHeight;
  const width = Math.max(0, Math.min(maxWidth, maxHeight * ratio));
  ui.frame.style.width = `${width}px`;
  ui.frame.style.height = `${width / ratio}px`;
}

function showPreviewError() {
  if (!clip.source) return;
  clip.previewReady = false;
  ui.frame.hidden = true;
  ui.previewError.hidden = false;
  updateAvailability();
}

function saveTimeInput(edge, input) {
  const value = parseTime(input.value);
  if (!Number.isFinite(value)) {
    input.value = formatTime(clip[edge]);
    notify('Enter a time in seconds or as mm:ss.sss.', 'error');
    return;
  }
  setTrimEdge(edge, value);
}

function loadSource(source, edits = {}) {
  ui.video.pause();
  clip.source = source;
  const savedStart = Number.isFinite(edits.start) ? Math.max(0, edits.start) : 0;
  const savedEnd = Number.isFinite(edits.end) ? edits.end : source?.duration ?? 0;
  const duration = source?.duration ?? Infinity;
  clip.start = savedStart < duration ? savedStart : 0;
  clip.end = savedEnd > clip.start ? Math.min(savedEnd, duration) : source?.duration ?? 0;
  clip.playhead = clip.start;
  clip.aspect = ['original', 'vertical', 'square'].includes(edits.aspect) ? edits.aspect : 'original';
  clip.cues = sortCues((edits.cues ?? []).filter(({ start }) => start < duration)
    .map(({ start, end, text }) => ({ start, end: Math.min(duration, end), text })));
  clip.burnSubtitles = Boolean(edits.burnSubtitles && clip.cues.length);
  clip.previewReady = false;
  closeCueEditor(false);
  shownCueCount = cuePageSize;

  const dimensions = source?.width && source.height ? ` · ${source.width} × ${source.height}` : '';
  ui.source.textContent = source ? `${source.name}${dimensions}` : 'NO VIDEO';
  ui.source.title = ui.source.textContent;
  ui.tracks.dataset.loaded = String(Boolean(source));
  ui.scrubber.max = String(source?.duration ?? 0);
  ui.ratios.querySelector(`[value="${clip.aspect}"]`).checked = true;
  ui.emptyPreview.hidden = Boolean(source);
  ui.emptyTrack.hidden = Boolean(source);
  ui.frame.hidden = true;
  ui.previewError.hidden = true;
  ui.suggestions.replaceChildren();
  ui.suggestions.hidden = true;
  ui.suggestionNote.textContent = source?.hasAudio !== false ? 'Find moments with louder audio.' : 'This video has no audio to analyze.';
  const length = source?.duration ?? 0;
  const tickPrecision = length < 1 ? 3 : Number(length < 10);
  Array.from(ui.tickLabels.children).forEach((tick, index, ticks) => {
    tick.textContent = formatTime(length * index / (ticks.length - 1), tickPrecision);
  });

  updateTrim();
  updateTimeline();
  renderCues();
  if (source) ui.video.src = source.previewUrl;
  else ui.video.removeAttribute('src');
  ui.video.load();
}

function adoptImportedSource(source) {
  const edits = project.sourceMissing ? currentEdits() : undefined;
  project.sourceMissing = false;
  loadSource(source, edits);
  markProjectDirty();
  if (edits && (edits.end > source.duration || edits.cues.some(({ end }) => end > source.duration))) {
    notify('The replacement video is shorter. Review the trim and subtitles before saving.');
  }
}

async function importVideo(file) {
  if (clip.operation || !ui.cueEditor.hidden || ui.discardDialog.open) return;
  if (!api) {
    notify('Open AutoClipper as a desktop app to work with local videos.', 'error');
    return;
  }
  if (!await confirmProjectChange('Opening a video will replace the current edit.') || clip.operation) return;

  clip.operation = 'opening';
  dismissNotification();
  updateAvailability();
  try {
    const source = file ? await api.importDroppedVideo(file) : await api.openVideo();
    if (source) adoptImportedSource(source);
  } catch (error) {
    notify(errorMessage(error, 'This file could not be opened.'), 'error');
  } finally {
    clip.operation = null;
    updateAvailability();
  }
}

function updatePlaybackButton() {
  const playing = !ui.video.paused && !ui.video.ended;
  ui.play.querySelector('use').setAttribute('href', playing ? '#icon-pause' : '#icon-play');
  ui.play.setAttribute('aria-label', playing ? 'Pause clip' : 'Play clip');
}

function trackPlayback() {
  if (!clip.previewReady || ui.video.paused) return;
  if (ui.video.currentTime >= clip.end) return seekTo(clip.end);
  clip.playhead = ui.video.currentTime;
  updateTimeline();
  playbackFrame = requestAnimationFrame(trackPlayback);
}

async function togglePlayback() {
  if (ui.play.disabled) return;
  if (!ui.video.paused) {
    ui.video.pause();
    return;
  }
  if (clip.playhead < clip.start || clip.playhead >= clip.end || ui.video.ended) seekTo(clip.start, false);
  try {
    await ui.video.play();
  } catch (error) {
    if (error?.name !== 'AbortError') notify('The video preview could not play.', 'error');
  }
}

function updateVolume() {
  const muted = ui.video.muted;
  ui.mute.querySelector('use').setAttribute('href', muted ? '#icon-muted' : '#icon-speaker');
  ui.mute.setAttribute('aria-label', muted ? 'Unmute preview' : 'Mute preview');
  ui.mute.title = muted ? 'Unmute preview' : 'Mute preview';
}

function renderSuggestions(suggestions) {
  ui.suggestions.replaceChildren();
  for (const { start, end } of suggestions) {
    const item = document.createElement('li');
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'suggestion-item';
    button.dataset.start = String(start);
    button.dataset.end = String(end);
    const label = document.createElement('span');
    label.textContent = `${formatTime(start)} – ${formatTime(end)}`;
    button.append(label);
    button.addEventListener('click', () => {
      if (clip.start !== start || clip.end !== end) markProjectDirty();
      clip.start = start;
      clip.end = end;
      updateTrim();
      updateAvailability();
      seekTo(start);
    });
    item.append(button);
    ui.suggestions.append(item);
  }

  ui.suggestions.hidden = suggestions.length === 0;
  ui.suggestionNote.textContent = suggestions.length
    ? 'Choose a moment to set the trim points.'
    : 'No distinct audio peaks found.';
  updateTrim();
}

async function suggestClips() {
  if (clip.operation === 'suggesting') {
    clip.cancellationRequested = true;
    updateAvailability();
    try {
      await api.cancelSuggestions();
    } catch (error) {
      clip.cancellationRequested = false;
      updateAvailability();
      notify(errorMessage(error, 'Could not cancel audio analysis.'), 'error');
    }
    return;
  }
  if (clip.operation || !clip.source?.hasAudio) return;

  const label = ui.suggest.querySelector('span');
  clip.operation = 'suggesting';
  dismissNotification();
  ui.suggestions.hidden = true;
  ui.suggestionProgress.hidden = false;
  ui.suggestionProgress.removeAttribute('value');
  ui.suggestionNote.textContent = 'Analyzing the audio track…';
  label.textContent = api.cancelSuggestions ? 'Cancel analysis' : 'Finding moments…';
  updateAvailability();
  try {
    const suggestions = await api.suggestClips();
    if (clip.cancellationRequested) {
      ui.suggestionNote.textContent = 'Audio analysis canceled.';
    } else {
      renderSuggestions(suggestions);
    }
  } catch (error) {
    ui.suggestionNote.textContent = clip.cancellationRequested ? 'Audio analysis canceled.' : 'Audio analysis did not finish.';
    if (!clip.cancellationRequested) notify(errorMessage(error, 'Could not analyze the audio.'), 'error');
  } finally {
    clip.operation = null;
    clip.cancellationRequested = false;
    ui.suggestionProgress.hidden = true;
    label.textContent = 'Find moments';
    updateAvailability();
  }
}

async function exportClip() {
  if (clip.operation || !clip.source) return;

  clip.operation = 'exporting';
  dismissNotification();
  ui.exportProgress.removeAttribute('value');
  ui.exportPercentage.textContent = '';
  ui.exportPanel.hidden = false;
  updateAvailability();
  try {
    const result = await api.exportClip(currentEdits());
    if (result) {
      const name = result.name || result.path?.split(/[\\/]/).at(-1);
      notify(name ? `Saved ${name}` : 'Clip saved.', 'success');
    } else if (clip.cancellationRequested) {
      notify('Export canceled.');
    }
  } catch (error) {
    notify(clip.cancellationRequested ? 'Export canceled.' : errorMessage(error, 'The clip could not be exported.'), clip.cancellationRequested ? 'info' : 'error');
  } finally {
    const restoreFocus = document.activeElement === ui.cancelExport;
    clip.operation = null;
    clip.cancellationRequested = false;
    ui.exportPanel.hidden = true;
    updateAvailability();
    if (restoreFocus) ui.export.focus();
  }
}

async function cancelExport() {
  if (clip.operation !== 'exporting' || clip.cancellationRequested) return;
  clip.cancellationRequested = true;
  updateAvailability();
  try {
    await api.cancelExport();
  } catch (error) {
    clip.cancellationRequested = false;
    updateAvailability();
    notify(errorMessage(error, 'Could not cancel export.'), 'error');
  }
}

function currentEdits() {
  return { start: clip.start, end: clip.end, aspect: clip.aspect, cues: clip.cues, burnSubtitles: clip.burnSubtitles };
}

function reportProjectDirty() {
  Promise.resolve(api?.setProjectDirty?.(project.dirty || !ui.cueEditor.hidden)).catch(() => {});
}

function showProjectStatus() {
  ui.projectTitle.textContent = project.current?.name ?? 'Clip editor';
  ui.projectStatus.hidden = !project.current && !project.dirty;
  ui.projectStatus.dataset.dirty = String(project.dirty);
  if (project.sourceMissing) {
    ui.projectStatus.textContent = 'Source file is missing. Open the video again to relink it.';
  } else {
    ui.projectStatus.textContent = project.dirty ? 'Unsaved changes' : 'Saved locally';
  }
  reportProjectDirty();
}

function markProjectDirty() {
  if (project.dirty) return;
  project.dirty = true;
  showProjectStatus();
}

function acceptProject(saved) {
  project.current = saved;
  project.dirty = false;
  showProjectStatus();
}

function requestProjectName(startFresh) {
  if (namingProject) return Promise.resolve(null);
  namingProject = true;
  ui.projectNameTitle.textContent = startFresh ? 'New project' : 'Save project';
  element('submit-project-name').textContent = startFresh ? 'Create project' : 'Save project';
  ui.projectName.value = '';
  ui.projectNameDialog.returnValue = '';
  setFieldError(ui.projectNameError);
  return new Promise((resolve) => {
    ui.projectNameDialog.addEventListener('close', () => {
      namingProject = false;
      resolve(ui.projectNameDialog.returnValue === 'create' ? ui.projectName.value.trim() : null);
    }, { once: true });
    ui.projectNameDialog.showModal();
  });
}

async function saveCurrentProject() {
  if (clip.operation || !api?.saveProject) return false;
  const name = project.current ? null : await requestProjectName(false);
  if (clip.operation || (!project.current && !name)) return false;
  clip.operation = 'saving-project';
  updateAvailability();
  try {
    const state = currentEdits();
    const saved = project.current
      ? await api.saveProject({ id: project.current.id, state })
      : await api.createProject({ name, state });
    acceptProject(saved);
    return true;
  } catch (error) {
    notify(errorMessage(error, 'The project could not be saved.'), 'error');
    return false;
  } finally {
    clip.operation = null;
    updateAvailability();
  }
}

async function confirmProjectChange(description) {
  if (!project.dirty) return true;
  if (confirmingProjectChange) return false;
  confirmingProjectChange = true;
  ui.discardDescription.textContent = description;
  ui.discardDialog.returnValue = '';
  try {
    const choice = await new Promise((resolve) => {
      ui.discardDialog.addEventListener('close', () => resolve(ui.discardDialog.returnValue), { once: true });
      ui.discardDialog.showModal();
    });
    if (choice === 'save') return await saveCurrentProject();
    return choice === 'discard';
  } finally {
    confirmingProjectChange = false;
  }
}

function projectItem({ id, name, updatedAt }) {
  const item = document.createElement('li');
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'project-item';
  const label = document.createElement('span');
  label.className = 'project-item-name';
  label.textContent = name;
  const metadata = document.createElement('span');
  metadata.className = 'project-item-meta';
  const date = new Date(updatedAt);
  metadata.textContent = id === project.current?.id ? 'Open' : Number.isNaN(date.valueOf()) ? '' : date.toLocaleDateString();
  button.append(label, metadata);
  button.addEventListener('click', () => void openSavedProject(id));
  item.append(button);
  return item;
}

async function showProjects() {
  if (!api?.listProjects || clip.operation || ui.projectsDialog.open) return;
  ui.projectList.replaceChildren();
  ui.projectsEmpty.hidden = false;
  ui.projectsEmpty.textContent = 'Loading projects…';
  ui.projectsDialog.showModal();
  try {
    const projects = await api.listProjects();
    ui.projectsEmpty.hidden = projects.length > 0;
    ui.projectsEmpty.textContent = 'No saved projects yet.';
    ui.projectList.replaceChildren(...projects.map(projectItem));
  } catch (error) {
    ui.projectsEmpty.textContent = errorMessage(error, 'Saved projects could not be loaded.');
  }
}

async function openSavedProject(id) {
  if (clip.operation) return;
  if (id === project.current?.id) {
    ui.projectsDialog.close();
    return;
  }
  if (!await confirmProjectChange('Opening another project will replace the current edit.') || clip.operation) return;
  clip.operation = 'opening-project';
  updateAvailability();
  try {
    const opened = await api.openProject(id);
    project.sourceMissing = Boolean(opened.sourceMissing);
    acceptProject({ id: opened.id, name: opened.name, updatedAt: opened.updatedAt });
    loadSource(opened.source ?? null, opened.state);
    ui.projectsDialog.close();
  } catch (error) {
    ui.projectsEmpty.hidden = false;
    ui.projectsEmpty.textContent = errorMessage(error, 'The project could not be opened.');
  } finally {
    clip.operation = null;
    updateAvailability();
  }
}

async function createBlankProject() {
  if (clip.operation || !await confirmProjectChange('Starting a new project will clear the editor.')) return;
  const name = await requestProjectName(true);
  if (!name || clip.operation) return;
  clip.operation = 'opening-project';
  updateAvailability();
  try {
    const state = { start: 0, end: 0, aspect: 'original', cues: [], burnSubtitles: false };
    const saved = await api.createProject({ name, state, startFresh: true });
    project.sourceMissing = false;
    acceptProject(saved);
    loadSource(null);
    ui.projectsDialog.close();
  } catch (error) {
    ui.projectsEmpty.hidden = false;
    ui.projectsEmpty.textContent = errorMessage(error, 'The project could not be created.');
  } finally {
    clip.operation = null;
    updateAvailability();
  }
}

async function openLinkImport() {
  if (!api?.importUrl || clip.operation || ui.linkDialog.open) return;
  if (!await confirmProjectChange('Importing a link will replace the current edit.') || clip.operation || ui.linkDialog.open) return;
  ui.linkForm.reset();
  ui.linkDurationField.hidden = true;
  ui.submitLink.textContent = 'Import video';
  ui.linkDialog.showModal();
  setFieldError(ui.linkError);
}

function showLinkProgress(progress) {
  const busy = clip.operation === 'importing-link';
  ui.linkProgressArea.hidden = !busy;
  ui.cancelLink.hidden = !busy;
  ui.cancelLink.disabled = clip.cancellationRequested;
  ui.closeLink.disabled = ui.submitLink.disabled = busy;
  ui.sourceLink.disabled = ui.linkMode.disabled = ui.linkDuration.disabled = ui.linkPermission.disabled = busy;
  if (!busy) return;
  const fraction = typeof progress === 'number' ? progress : progress?.fraction;
  const message = typeof progress?.message === 'string' ? progress.message : '';
  if (Number.isFinite(fraction)) {
    ui.linkProgress.value = clamp(fraction, 0, 1);
    const percent = `${Math.floor(ui.linkProgress.value * 100)}%`;
    const label = ui.linkMode.value === 'live' ? 'Recording' : 'Importing';
    ui.linkProgressText.textContent = message ? `${message} ${percent}` : `${label} ${percent}`;
  } else {
    ui.linkProgress.removeAttribute('value');
    ui.linkProgressText.textContent = message || 'Connecting…';
  }
}

async function importLink() {
  if (clip.operation) return;
  const url = ui.sourceLink.value.trim();
  let parsed;
  try { parsed = new URL(url); } catch {}
  if (!parsed || !['http:', 'https:'].includes(parsed.protocol) || parsed.username || parsed.password) {
    setFieldError(ui.linkError, 'Enter a public HTTP or HTTPS link without sign-in details.');
    return;
  }
  const mode = ui.linkMode.value;
  const duration = Number(ui.linkDuration.value);
  clip.operation = 'importing-link';
  setFieldError(ui.linkError);
  showLinkProgress();
  updateAvailability();
  ui.cancelLink.focus();
  try {
    const source = await api.importUrl({ url, mode, duration, permission: ui.linkPermission.checked });
    if (source) {
      adoptImportedSource(source);
      ui.linkDialog.close();
      ui.sourceLink.value = '';
    } else if (clip.cancellationRequested) {
      setFieldError(ui.linkError, 'Import canceled.');
    }
  } catch (error) {
    setFieldError(ui.linkError, clip.cancellationRequested ? 'Import canceled.' : errorMessage(error, 'The link could not be imported.'));
  } finally {
    clip.operation = null;
    clip.cancellationRequested = false;
    showLinkProgress();
    updateAvailability();
  }
}

async function cancelLinkImport() {
  if (clip.operation !== 'importing-link' || clip.cancellationRequested) return;
  clip.cancellationRequested = true;
  ui.cancelLink.disabled = true;
  ui.linkProgressText.textContent = 'Canceling import…';
  try {
    await api.cancelImport();
  } catch (error) {
    clip.cancellationRequested = false;
    ui.cancelLink.disabled = false;
    setFieldError(ui.linkError, errorMessage(error, 'The import could not be canceled.'));
  }
}

function updateSubtitlePreview() {
  const active = [];
  for (const cue of clip.cues) {
    if (cue.start > clip.playhead) break;
    if (cue.end > clip.playhead) active.push(cue.text);
  }
  const text = active.join('\n');
  if (ui.subtitlePreview.textContent !== text) ui.subtitlePreview.textContent = text;
  ui.subtitlePreview.hidden = !text;
}

function sortCues(cues) {
  return cues.sort((first, second) => first.start - second.start || first.end - second.end);
}

function makeCueRow(cue, index) {
  const item = document.createElement('li');
  const seek = document.createElement('button');
  seek.type = 'button';
  seek.className = 'text-button cue-line';
  seek.title = 'Seek to this subtitle';
  const timing = document.createElement('span');
  timing.className = 'cue-time';
  timing.textContent = `${formatTime(cue.start)} – ${formatTime(cue.end)}`;
  const content = document.createElement('span');
  content.className = 'cue-copy';
  content.textContent = cue.text;
  seek.append(timing, content);
  seek.addEventListener('click', () => seekTo(cue.start));

  const edit = document.createElement('button');
  edit.type = 'button';
  edit.className = 'button button-secondary';
  edit.textContent = 'Edit';
  edit.setAttribute('aria-label', `Edit subtitle ${index + 1}`);
  edit.addEventListener('click', () => editCue(index));

  const remove = document.createElement('button');
  remove.type = 'button';
  remove.className = 'icon-button';
  remove.textContent = '×';
  remove.setAttribute('aria-label', `Remove subtitle ${index + 1}`);
  remove.addEventListener('click', () => {
    clip.cues.splice(index, 1);
    updateCues();
    (ui.cueList.children[Math.min(index, ui.cueList.children.length - 1)]?.querySelector('.cue-line') ?? ui.addSubtitle).focus();
  });
  item.append(seek, edit, remove);
  return item;
}

function renderCues() {
  const count = clip.cues.length;
  ui.subtitleCount.textContent = count ? `${count} ${count === 1 ? 'subtitle' : 'subtitles'}` : 'No subtitles';
  ui.cueList.hidden = count === 0;
  ui.cueList.replaceChildren(...clip.cues.slice(0, shownCueCount).map(makeCueRow));
  ui.showMoreCues.hidden = shownCueCount >= count;
  ui.burnSubtitles.checked = clip.burnSubtitles;
  updateSubtitlePreview();
}

function updateCues() {
  if (clip.cues.length === 0) clip.burnSubtitles = false;
  markProjectDirty();
  renderCues();
  updateAvailability();
}

function editCue(index = null) {
  if (!clip.source || clip.operation || !ui.cueEditor.hidden) return;
  if (index === null && clip.cues.length >= maxCueCount) {
    notify('A project can have up to 2,000 subtitle cues.', 'error');
    return;
  }
  editingCue = index;
  const previous = clip.cues[index];
  const maximumStart = Math.max(0, clip.source.duration - 0.1);
  const start = previous?.start ?? Math.min(clip.playhead, maximumStart);
  const end = previous?.end ?? Math.min(clip.source.duration, start + 2);
  ui.cueStart.value = formatTime(start);
  ui.cueEnd.value = formatTime(end);
  ui.cueText.value = previous?.text ?? '';
  setFieldError(ui.cueError);
  ui.cueEditor.hidden = false;
  reportProjectDirty();
  updateAvailability();
  ui.cueText.focus();
}

function closeCueEditor(restoreFocus = true) {
  editingCue = null;
  ui.cueEditor.hidden = true;
  if (restoreFocus) {
    reportProjectDirty();
    updateAvailability();
    ui.addSubtitle.focus();
  }
}

function saveCue() {
  if (!clip.source || clip.operation || ui.cueEditor.hidden) return;
  const start = parseTime(ui.cueStart.value);
  let end = parseTime(ui.cueEnd.value);
  const text = ui.cueText.value.replace(/[\u2028\u2029]/g, '\n').split('\n')
    .map((line) => line.trim()).filter(Boolean).join('\n');
  if (Math.abs(end - clip.source.duration) < 0.001) end = clip.source.duration;
  if (!Number.isFinite(start) || !Number.isFinite(end) || start < 0 || end - start + 1e-9 < 0.001 || end > clip.source.duration) {
    setFieldError(ui.cueError, 'Enter an end time after the start, within the video. Use seconds or mm:ss.sss.');
    return;
  }
  if (!text) {
    setFieldError(ui.cueError, 'Enter subtitle text.');
    ui.cueText.focus();
    return;
  }
  const cue = { start, end, text };
  if (editingCue === null) clip.cues.push(cue);
  else clip.cues[editingCue] = cue;
  sortCues(clip.cues);
  closeCueEditor(false);
  updateCues();
  seekTo(start);
  ui.addSubtitle.focus();
}

function addSubtitleCues(cues) {
  const duration = clip.source.duration;
  const usable = cues.filter(({ start, end }) => start < duration && end > 0)
    .map(({ start, end, text }) => ({ start: Math.max(0, start), end: Math.min(duration, end), text }));
  if (!usable.length) throw new Error('No subtitles overlap the video.');
  const existing = new Set(clip.cues.map((cue) => JSON.stringify([cue.start, cue.end, cue.text])));
  const additions = usable.filter((cue) => {
    const key = JSON.stringify([cue.start, cue.end, cue.text]);
    if (existing.has(key)) return false;
    existing.add(key);
    return true;
  });
  if (!additions.length) return 0;
  if (clip.cues.length + additions.length > maxCueCount) throw new Error('A project can have up to 2,000 subtitle cues.');
  clip.cues = sortCues([...clip.cues, ...additions]);
  updateCues();
  return additions.length;
}

async function importSubtitleFile() {
  if (clip.operation || !clip.source) return;
  clip.operation = 'subtitles';
  updateAvailability();
  try {
    const cues = await api.importSubtitles();
    if (cues) {
      const added = addSubtitleCues(cues);
      notify(added ? `Added ${added} ${added === 1 ? 'subtitle' : 'subtitles'}.` : 'These subtitles are already in the project.', 'success');
    }
  } catch (error) {
    notify(errorMessage(error, 'The subtitle file could not be opened.'), 'error');
  } finally {
    clip.operation = null;
    updateAvailability();
    ui.importSubtitles.focus();
  }
}

async function saveSubtitleFile() {
  if (clip.operation || !clip.source) return;
  const { start, end, cues } = currentEdits();
  clip.operation = 'subtitles';
  updateAvailability();
  try {
    const output = await api.exportSubtitles({ start, end, cues });
    if (output) notify(output.name ? `Saved ${output.name}` : 'Subtitles saved.', 'success');
  } catch (error) {
    notify(errorMessage(error, 'The subtitle file could not be saved.'), 'error');
  } finally {
    clip.operation = null;
    updateAvailability();
    ui.exportSubtitles.focus();
  }
}

async function timeTranscript() {
  if (clip.operation || !clip.source) return;
  const text = ui.transcriptText.value.trim();
  if (!text) {
    setFieldError(ui.transcriptError, 'Enter a transcript to estimate subtitle timings.');
    return;
  }
  clip.operation = 'timing-subtitles';
  setFieldError(ui.transcriptError);
  ui.closeTranscript.disabled = ui.submitTranscript.disabled = ui.transcriptText.disabled = true;
  ui.submitTranscript.textContent = 'Estimating timings…';
  ui.transcriptProgress.hidden = false;
  ui.transcriptProgress.removeAttribute('value');
  updateAvailability();
  try {
    const cues = await api.estimateSubtitles({ text, start: clip.start, end: clip.end });
    if (cues) {
      const added = addSubtitleCues(cues);
      ui.transcriptDialog.close();
      ui.transcriptText.value = '';
      notify(added ? `Added ${added} ${added === 1 ? 'subtitle' : 'subtitles'} with estimated timings.` : 'These subtitles are already in the project.', 'success');
    }
  } catch (error) {
    setFieldError(ui.transcriptError, errorMessage(error, 'Subtitle timings could not be estimated.'));
  } finally {
    clip.operation = null;
    ui.closeTranscript.disabled = ui.submitTranscript.disabled = ui.transcriptText.disabled = false;
    ui.submitTranscript.textContent = 'Estimate timings';
    ui.transcriptProgress.hidden = true;
    updateAvailability();
  }
}

async function showPolicy(kind) {
  if (!api?.readPolicy || ui.policyDialog.open) return;
  ui.policyTitle.textContent = kind === 'privacy' ? 'Privacy policy' : 'Terms of use';
  ui.policyBody.textContent = 'Loading…';
  ui.policyDialog.showModal();
  try {
    const { title, body } = await api.readPolicy(kind);
    ui.policyTitle.textContent = title;
    const sections = [];
    for (const line of body.trim().split(/\r?\n/)) {
      const text = line.trim();
      if (!text || text.startsWith('# ')) continue;
      const heading = text.startsWith('## ');
      const part = document.createElement(heading ? 'h3' : 'p');
      part.textContent = heading ? text.slice(3) : text;
      sections.push(part);
    }
    ui.policyBody.replaceChildren(...sections);
  } catch (error) {
    ui.policyBody.textContent = errorMessage(error, 'This document could not be loaded.');
  }
}

function timelineTime(clientX) {
  const bounds = ui.rangeTrack.getBoundingClientRect();
  return clamp((clientX - bounds.left) / bounds.width, 0, 1) * clip.source.duration;
}

function bindTrimHandle(handle, edge) {
  handle.addEventListener('pointerdown', (event) => {
    if (handle.disabled || event.button !== 0) return;
    event.stopPropagation();
    handle.setPointerCapture(event.pointerId);
  });
  handle.addEventListener('pointermove', (event) => {
    if (!handle.hasPointerCapture(event.pointerId)) return;
    setTrimEdge(edge, timelineTime(event.clientX));
  });
  handle.addEventListener('keydown', (event) => {
    const step = event.shiftKey ? 1 : 0.1;
    const targets = {
      ArrowLeft: clip[edge] - step,
      ArrowDown: clip[edge] - step,
      ArrowRight: clip[edge] + step,
      ArrowUp: clip[edge] + step,
      Home: 0,
      End: clip.source?.duration,
    };
    if (!Object.hasOwn(targets, event.key)) return;
    event.preventDefault();
    setTrimEdge(edge, targets[event.key]);
  });
}

function isFileDrag(event) {
  return event.dataTransfer?.types.includes('Files');
}

document.addEventListener('dragenter', (event) => {
  if (!isFileDrag(event)) return;
  event.preventDefault();
  dragDepth += 1;
  ui.dropOverlay.hidden = Boolean(clip.operation);
});
document.addEventListener('dragover', (event) => {
  if (!isFileDrag(event)) return;
  event.preventDefault();
  event.dataTransfer.dropEffect = clip.operation ? 'none' : 'copy';
});
document.addEventListener('dragleave', (event) => {
  if (!isFileDrag(event)) return;
  dragDepth = Math.max(0, dragDepth - 1);
  if (dragDepth === 0) ui.dropOverlay.hidden = true;
});
document.addEventListener('drop', (event) => {
  if (!isFileDrag(event)) return;
  event.preventDefault();
  dragDepth = 0;
  ui.dropOverlay.hidden = true;
  if (api?.onFileDrop || document.querySelector('dialog[open]')) return;
  const { files } = event.dataTransfer;
  if (files.length === 1) void importVideo(files[0]);
  if (files.length > 1) notify('Drop one video at a time.', 'error');
});

if (api?.onFileDrop) {
  Promise.resolve(api.onFileDrop((path, count = 1) => {
    dragDepth = 0;
    ui.dropOverlay.hidden = true;
    if (document.querySelector('dialog[open]')) return;
    if (count > 1) notify('Drop one video at a time.', 'error');
    else if (path) void importVideo(path);
  })).catch(() => {});
}

ui.open.addEventListener('click', () => void importVideo());
ui.browse.addEventListener('click', () => void importVideo());
ui.export.addEventListener('click', () => void exportClip());
ui.cancelExport.addEventListener('click', () => void cancelExport());
ui.suggest.addEventListener('click', () => void suggestClips());
ui.dismissNotification.addEventListener('click', dismissNotification);
ui.openProjects.addEventListener('click', () => void showProjects());
ui.saveProject.addEventListener('click', () => void saveCurrentProject());
ui.newProject.addEventListener('click', () => void createBlankProject());
element('close-projects').addEventListener('click', () => ui.projectsDialog.close());
ui.projectsDialog.addEventListener('cancel', (event) => {
  if (clip.operation) event.preventDefault();
});
element('project-name-form').addEventListener('submit', (event) => {
  event.preventDefault();
  if (ui.projectName.value.trim()) ui.projectNameDialog.close('create');
  else setFieldError(ui.projectNameError, 'Enter a project name.');
});
element('cancel-project-name').addEventListener('click', () => ui.projectNameDialog.close());
ui.openLink.addEventListener('click', () => void openLinkImport());
ui.closeLink.addEventListener('click', () => ui.linkDialog.close());
ui.linkDialog.addEventListener('cancel', (event) => {
  if (clip.operation === 'importing-link') event.preventDefault();
});
ui.linkDialog.addEventListener('close', () => { ui.sourceLink.value = ''; });
ui.linkMode.addEventListener('change', () => {
  const live = ui.linkMode.value === 'live';
  ui.linkDurationField.hidden = !live;
  ui.submitLink.textContent = live ? 'Start recording' : 'Import video';
});
ui.linkForm.addEventListener('submit', (event) => {
  event.preventDefault();
  void importLink();
});
ui.cancelLink.addEventListener('click', () => void cancelLinkImport());
ui.addSubtitle.addEventListener('click', () => editCue());
ui.burnSubtitles.addEventListener('change', () => {
  clip.burnSubtitles = ui.burnSubtitles.checked;
  markProjectDirty();
});
element('save-cue').addEventListener('click', saveCue);
element('cancel-cue').addEventListener('click', () => closeCueEditor());
ui.showMoreCues.addEventListener('click', () => {
  const firstNew = shownCueCount;
  shownCueCount += cuePageSize;
  renderCues();
  updateAvailability();
  ui.cueList.children[firstNew]?.querySelector('.cue-line').focus();
});
ui.importSubtitles.addEventListener('click', () => void importSubtitleFile());
ui.exportSubtitles.addEventListener('click', () => void saveSubtitleFile());
ui.openTranscript.addEventListener('click', () => {
  setFieldError(ui.transcriptError);
  ui.transcriptDialog.showModal();
});
ui.closeTranscript.addEventListener('click', () => ui.transcriptDialog.close());
ui.transcriptDialog.addEventListener('cancel', (event) => {
  if (clip.operation === 'timing-subtitles') event.preventDefault();
});
ui.transcriptForm.addEventListener('submit', (event) => {
  event.preventDefault();
  void timeTranscript();
});
document.querySelectorAll('[data-policy]').forEach((button) => {
  button.addEventListener('click', () => void showPolicy(button.dataset.policy));
});
element('close-policy').addEventListener('click', () => ui.policyDialog.close());
ui.jumpStart.addEventListener('click', () => seekTo(clip.start));
ui.jumpEnd.addEventListener('click', () => seekTo(clip.end));
ui.play.addEventListener('click', () => void togglePlayback());
ui.video.addEventListener('click', () => void togglePlayback());
ui.mute.addEventListener('click', () => { ui.video.muted = !ui.video.muted; });
ui.video.addEventListener('volumechange', updateVolume);
ui.video.addEventListener('loadedmetadata', () => {
  if (!Number.isFinite(ui.video.duration) || !ui.video.videoWidth || !ui.video.videoHeight) {
    showPreviewError();
    return;
  }
  clip.previewReady = true;
  ui.frame.hidden = false;
  ui.previewError.hidden = true;
  seekTo(clip.playhead, false);
  fitPreview();
  updateAvailability();
});
ui.video.addEventListener('error', showPreviewError);
ui.video.addEventListener('play', () => {
  updatePlaybackButton();
  cancelAnimationFrame(playbackFrame);
  playbackFrame = requestAnimationFrame(trackPlayback);
});
ui.video.addEventListener('pause', () => {
  updatePlaybackButton();
  cancelAnimationFrame(playbackFrame);
});
ui.video.addEventListener('ended', () => {
  updatePlaybackButton();
  cancelAnimationFrame(playbackFrame);
  seekTo(clip.end);
});
ui.video.addEventListener('timeupdate', () => {
  if (clip.previewReady && !ui.video.paused && ui.video.currentTime >= clip.end) seekTo(clip.end);
});
new ResizeObserver(fitPreview).observe(ui.dropZone);

for (const edge of ['start', 'end']) {
  const input = ui[edge];
  input.addEventListener('change', () => saveTimeInput(edge, input));
  input.addEventListener('keydown', (event) => {
    if (event.key === 'Enter') input.blur();
    if (event.key === 'Escape') {
      input.value = formatTime(clip[edge]);
      input.blur();
    }
  });
}

ui.ratios.addEventListener('change', (event) => {
  if (event.target.value !== clip.aspect) markProjectDirty();
  clip.aspect = event.target.value;
  fitPreview();
});
ui.scrubber.addEventListener('input', () => seekTo(ui.scrubber.valueAsNumber));
ui.rangeTrack.addEventListener('pointerdown', (event) => {
  if (!ui.scrubber.disabled && event.button === 0) seekTo(timelineTime(event.clientX));
});
bindTrimHandle(ui.trimIn, 'start');
bindTrimHandle(ui.trimOut, 'end');

document.addEventListener('keydown', (event) => {
  if (event.defaultPrevented || event.repeat || event.altKey || event.ctrlKey || event.metaKey) return;
  const target = event.target;
  if (!(target instanceof Element) || target.closest('dialog, input[type="text"], input[type="url"], textarea, select, [contenteditable]')) return;

  if (event.code === 'Space' && !target.closest('input, button, a') && !ui.play.disabled) {
    event.preventDefault();
    void togglePlayback();
  }
  if (event.code === 'KeyI' && !ui.start.disabled) setTrimEdge('start', clip.playhead, false);
  if (event.code === 'KeyO' && !ui.end.disabled) setTrimEdge('end', clip.playhead, false);
});

api?.onExportProgress((fraction) => {
  if (clip.operation !== 'exporting' || !Number.isFinite(fraction)) return;
  ui.exportProgress.value = clamp(fraction, 0, 1);
  ui.exportPercentage.textContent = `${Math.floor(ui.exportProgress.value * 100)}%`;
});
api?.onSuggestionProgress?.((fraction) => {
  if (clip.operation === 'suggesting' && Number.isFinite(fraction)) {
    ui.suggestionProgress.value = clamp(fraction, 0, 1);
  }
});
api?.onImportProgress?.((progress) => {
  if (clip.operation === 'importing-link' && !clip.cancellationRequested) showLinkProgress(progress);
});
api?.onSubtitleProgress?.((fraction) => {
  if (clip.operation === 'timing-subtitles' && Number.isFinite(fraction)) {
    ui.transcriptProgress.value = clamp(fraction, 0, 1);
  }
});

updateAvailability();

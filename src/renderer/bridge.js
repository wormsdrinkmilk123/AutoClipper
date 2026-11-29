'use strict';

if (window.__TAURI__) {
  const { core, event, webview } = window.__TAURI__;
  const invoke = (command, parameters) => core.invoke(command, parameters).catch((error) => {
    throw new Error(typeof error === 'string' ? error : error?.message || 'The operation could not be completed.');
  });
  const subscribe = (name, callback) => event.listen(name, ({ payload }) => callback(payload));
  const withPreview = (source) => {
    if (!source) return null;
    const { previewPath, ...details } = source;
    return { ...details, previewUrl: core.convertFileSrc(previewPath) };
  };

  window.autoClipper = Object.freeze({
    openVideo: () => invoke('open_video').then(withPreview),
    importDroppedVideo: (path) => invoke('import_dropped_video', { path }).then(withPreview),
    onFileDrop: (callback) => webview.getCurrentWebview().onDragDropEvent(({ payload }) => {
      if (payload.type === 'drop') callback(payload.paths.length === 1 ? payload.paths[0] : null, payload.paths.length);
    }),
    importUrl: (request) => invoke('import_url', { request }).then(withPreview),
    cancelImport: () => invoke('cancel_import'),
    onImportProgress: (callback) => subscribe('autoclip:import-progress', callback),
    suggestClips: (options = {}) => invoke('suggest_clips', options),
    cancelSuggestions: () => invoke('cancel_suggestions'),
    onSuggestionProgress: (callback) => subscribe('autoclip:suggestion-progress', callback),
    listProjects: () => invoke('list_projects'),
    createProject: (request) => invoke('create_project', { request }),
    openProject: (id) => invoke('open_project', { id }).then((project) => ({ ...project, source: withPreview(project.source) })),
    saveProject: (request) => invoke('save_project', { request }),
    setProjectDirty: (dirty) => invoke('set_project_dirty', { dirty }),
    importSubtitles: () => invoke('import_subtitles'),
    estimateSubtitles: (request) => invoke('estimate_subtitles', { request }),
    onSubtitleProgress: (callback) => subscribe('autoclip:subtitle-progress', callback),
    exportSubtitles: (request) => invoke('export_subtitles', { request }),
    exportClip: (request) => invoke('export_clip', { request }),
    cancelExport: () => invoke('cancel_export'),
    onExportProgress: (callback) => subscribe('autoclip:export-progress', callback),
    readPolicy: (kind) => invoke('read_policy', { kind }),
  });
}

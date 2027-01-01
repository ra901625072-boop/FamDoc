import { useState, useRef, useEffect } from 'react';
import { useSearchParams } from 'react-router-dom';
import { motion, AnimatePresence } from 'motion/react';
import {
  useFolders,
  useFiles,
  useCreateFolder,
  useRenameFolder,
  useMoveFolder,
  useDeleteFolder,
  useRenameFile,
  useMoveFile,
  useDeleteFile,
} from '../api/hooks';
import { api } from '../api/client';
import { useVaultStore } from '../stores/useVaultStore';
import { uploadService } from '../services/uploadManager';
import { confirmDialog } from '../stores/useConfirmStore';
import { toast } from '../stores/useToastStore';
import { playSound } from '../lib/sound';
import type { FileItem, Folder } from '../api/types';
import {
  modalBackdropVariants,
  modalDialogVariants,
  dropdownVariants,
  springs,
} from '../lib/motion';

export function VaultPage() {
  const [searchParams] = useSearchParams();
  const {
    currentFolderId,
    setCurrentFolderId,
    viewMode,
    setViewMode,
    searchQuery,
    setSearchQuery,
    selectedCategory,
    setSelectedCategory,
    activePreviewFile,
    setActivePreviewFile,
    activeShareFile,
    setActiveShareFile,
    selectedFileIds,
    toggleSelectFile,
    clearSelectedFiles,
    selectAllFiles,
  } = useVaultStore();

  const fileInputRef = useRef<HTMLInputElement>(null);
  const [selectedFolderIds, setSelectedFolderIds] = useState<number[]>([]);
  const [isNewFolderOpen, setIsNewFolderOpen] = useState(false);
  const [newFolderName, setNewFolderName] = useState('');
  const [renamingItem, setRenamingItem] = useState<{ id: number; name: string; type: 'file' | 'folder' } | null>(null);
  const [renameValue, setRenameValue] = useState('');
  const [movingItem, setMovingItem] = useState<{ id: number; name: string; type: 'file' | 'folder' } | null>(null);
  const [destinationFolderId, setDestinationFolderId] = useState<number | null>(null);
  const [isBulkMoveOpen, setIsBulkMoveOpen] = useState(false);
  const [bulkDestinationFolderId, setBulkDestinationFolderId] = useState<number | null>(null);
  const [isDragOver, setIsDragOver] = useState(false);
  const [activeMenuId, setActiveMenuId] = useState<string | null>(null);
  const [mobileFabOpen, setMobileFabOpen] = useState(false);
  const [previewZoom, setPreviewZoom] = useState(1);

  const { data: allFolders = [], refetch: refetchFolders } = useFolders();
  const { data: allFiles = [], refetch: refetchFiles } = useFiles(currentFolderId);
  const createFolderMut = useCreateFolder();
  const renameFolderMut = useRenameFolder();
  const moveFolderMut = useMoveFolder();
  const deleteFolderMut = useDeleteFolder();
  const renameFileMut = useRenameFile();
  const moveFileMut = useMoveFile();
  const deleteFileMut = useDeleteFile();

  useEffect(() => {
    const handleOutsideClick = (e: MouseEvent) => {
      const target = e.target as HTMLElement;
      if (!target.closest('.dropdown-menu') && !target.closest('.item-actions-trigger')) {
        setActiveMenuId(null);
      }
    };
    window.addEventListener('click', handleOutsideClick);
    return () => window.removeEventListener('click', handleOutsideClick);
  }, []);

  useEffect(() => {
    const fid = searchParams.get('folder_id');
    if (fid) {
      const parsed = parseInt(fid, 10);
      if (!isNaN(parsed)) setCurrentFolderId(parsed);
    }
    const act = searchParams.get('action');
    if (act === 'new-folder') setIsNewFolderOpen(true);
    if (act === 'upload') fileInputRef.current?.click();

    const prevId = searchParams.get('preview');
    if (prevId && allFiles.length > 0) {
      const target = allFiles.find((f) => f.id === Number(prevId));
      if (target) setActivePreviewFile(target);
    }
  }, [searchParams, setCurrentFolderId, allFiles, setActivePreviewFile]);

  const currentSubfolders = allFolders.filter((f) =>
    currentFolderId === null ? !f.parent_id : f.parent_id === currentFolderId
  );
  const currentFolder = allFolders.find((f) => f.id === currentFolderId);

  const filteredFiles = allFiles.filter((file) => {
    if (searchQuery && !file.filename.toLowerCase().includes(searchQuery.toLowerCase())) {
      return false;
    }
    if (selectedCategory) {
      const cat = selectedCategory.toLowerCase();
      const mime = (file.file_type || '').toLowerCase();
      const fn = file.filename.toLowerCase();
      if (cat === 'video' && !mime.includes('video') && !/\.(mp4|mkv|webm|mov|avi|flv|wmv|m4v)$/i.test(fn)) return false;
      if (cat === 'pdf' && !mime.includes('pdf') && !/\.pdf$/i.test(fn)) return false;
      if (cat === 'image' && !mime.includes('image') && !/\.(jpg|jpeg|png|webp|gif|bmp|svg|tiff|ico)$/i.test(fn)) return false;
      if (cat === 'document' && !mime.includes('word') && !mime.includes('document') && !/\.(docx|doc|odt|rtf)$/i.test(fn)) return false;
      if (cat === 'sheet' && !mime.includes('sheet') && !mime.includes('excel') && !/\.(xlsx|xls|csv)$/i.test(fn)) return false;
      if (cat === 'text' && !mime.includes('text') && !/\.txt$/i.test(fn)) return false;
    }
    return true;
  });

  useEffect(() => {
    setPreviewZoom(1);
  }, [activePreviewFile?.id]);

  const activeFileIndex = activePreviewFile ? filteredFiles.findIndex((f) => f.id === activePreviewFile.id) : -1;
  const hasPrevFile = activeFileIndex > 0;
  const hasNextFile = activeFileIndex >= 0 && activeFileIndex < filteredFiles.length - 1;

  const handlePrevFile = () => {
    if (hasPrevFile) {
      playSound('nav');
      setActivePreviewFile(filteredFiles[activeFileIndex - 1]);
    }
  };

  const handleNextFile = () => {
    if (hasNextFile) {
      playSound('nav');
      setActivePreviewFile(filteredFiles[activeFileIndex + 1]);
    }
  };

  useEffect(() => {
    const handleGlobalKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        if (activeMenuId) setActiveMenuId(null);
        else if (isNewFolderOpen) {
          playSound('modalClose');
          setIsNewFolderOpen(false);
        } else if (renamingItem) {
          playSound('modalClose');
          setRenamingItem(null);
        } else if (movingItem) {
          playSound('modalClose');
          setMovingItem(null);
        } else if (isBulkMoveOpen) {
          playSound('modalClose');
          setIsBulkMoveOpen(false);
        } else if (activeShareFile) {
          playSound('modalClose');
          setActiveShareFile(null);
        } else if (activePreviewFile) {
          playSound('modalClose');
          setActivePreviewFile(null);
        }
      }
      if (!activePreviewFile) return;
      if (e.key === 'ArrowLeft' && hasPrevFile) handlePrevFile();
      else if (e.key === 'ArrowRight' && hasNextFile) handleNextFile();
      else if (e.key === '+' || e.key === '=') setPreviewZoom((z) => Math.min(3, z + 0.25));
      else if (e.key === '-') setPreviewZoom((z) => Math.max(0.5, z - 0.25));
      else if (e.key === '0') setPreviewZoom(1);
    };
    window.addEventListener('keydown', handleGlobalKey);
    return () => window.removeEventListener('keydown', handleGlobalKey);
  }, [activePreviewFile, hasPrevFile, hasNextFile, activeFileIndex, activeMenuId, isNewFolderOpen, renamingItem, movingItem, isBulkMoveOpen, activeShareFile]);

  useEffect(() => {
    const handleUploadCompleted = () => {
      refetchFiles();
      refetchFolders();
    };
    window.addEventListener('famdoc:upload-completed', handleUploadCompleted);
    return () => window.removeEventListener('famdoc:upload-completed', handleUploadCompleted);
  }, [refetchFiles, refetchFolders]);

  const getBreadcrumbs = (): Array<{ id: number | null; name: string }> => {
    const chain: Array<{ id: number | null; name: string }> = [{ id: null, name: 'Root Vault' }];
    if (!currentFolderId) return chain;
    let curr: Folder | undefined = currentFolder;
    const path: Array<{ id: number | null; name: string }> = [];
    while (curr) {
      path.unshift({ id: curr.id, name: curr.name });
      curr = allFolders.find((f) => f.id === curr?.parent_id);
    }
    return [...chain, ...path];
  };

  const handleClearSelection = () => {
    setSelectedFolderIds([]);
    clearSelectedFiles();
  };

  const handleCreateFolder = async (e: React.FormEvent) => {
    e.preventDefault();
    const name = newFolderName.trim();
    if (!name) return;
    try {
      await createFolderMut.mutateAsync({ name, parentId: currentFolderId });
      setNewFolderName('');
      setIsNewFolderOpen(false);
      toast.success(`Created folder "${name}".`);
      refetchFolders();
    } catch (err: unknown) {
      toast.error(err instanceof Error ? err.message : 'Failed to create folder.');
    }
  };

  const handleRename = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!renamingItem || !renameValue.trim()) return;
    const nextName = renameValue.trim();
    try {
      if (renamingItem.type === 'folder') {
        await renameFolderMut.mutateAsync({ folderId: renamingItem.id, name: nextName });
      } else {
        await renameFileMut.mutateAsync({ fileId: renamingItem.id, filename: nextName });
      }
      setRenamingItem(null);
      toast.success(`Renamed to "${nextName}".`);
      refetchFolders();
      refetchFiles();
    } catch (err: unknown) {
      toast.error(err instanceof Error ? err.message : 'Failed to rename item.');
    }
  };

  const handleFileUpload = (e: React.ChangeEvent<HTMLInputElement>) => {
    if (e.target.files && e.target.files.length > 0) {
      const count = e.target.files.length;
      uploadService.addFiles(e.target.files, currentFolderId);
      toast.info(`Added ${count} file${count > 1 ? 's' : ''} to upload queue.`, { sound: false });
      e.target.value = '';
    }
  };

  const handleDrop = (e: React.DragEvent) => {
    e.preventDefault();
    setIsDragOver(false);
    if (e.dataTransfer.files && e.dataTransfer.files.length > 0) {
      const count = e.dataTransfer.files.length;
      uploadService.addFiles(e.dataTransfer.files, currentFolderId);
      toast.info(`Dropped ${count} file${count > 1 ? 's' : ''} into upload queue.`, { sound: false });
    }
  };

  const handleMoveSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!movingItem) return;
    try {
      if (movingItem.type === 'folder') {
        await moveFolderMut.mutateAsync({ folderId: movingItem.id, parentId: destinationFolderId });
      } else {
        await moveFileMut.mutateAsync({ fileId: movingItem.id, folderId: destinationFolderId });
      }
      toast.success(`Moved "${movingItem.name}".`);
      setMovingItem(null);
      refetchFolders();
      refetchFiles();
    } catch (err: unknown) {
      toast.error(err instanceof Error ? err.message : 'Failed to move item.');
    }
  };

  const handleBulkMoveSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    const count = selectedFolderIds.length + selectedFileIds.length;
    try {
      for (const folderId of selectedFolderIds) {
        await moveFolderMut.mutateAsync({ folderId, parentId: bulkDestinationFolderId });
      }
      for (const fileId of selectedFileIds) {
        await moveFileMut.mutateAsync({ fileId, folderId: bulkDestinationFolderId });
      }
      handleClearSelection();
      setIsBulkMoveOpen(false);
      toast.success(`Moved ${count} item${count > 1 ? 's' : ''}.`);
      refetchFolders();
      refetchFiles();
    } catch (err: unknown) {
      toast.error(err instanceof Error ? err.message : 'Failed to move selected items.');
    }
  };

  const handleDeleteFolder = async (folder: Folder) => {
    setActiveMenuId(null);
    const ok = await confirmDialog({
      title: `Move "${folder.name}" to trash?`,
      description: 'You can recover this folder and its contents later from the Recycle Bin.',
      confirmLabel: 'Move to Trash',
      tone: 'danger',
    });
    if (!ok) return;
    try {
      await deleteFolderMut.mutateAsync(folder.id);
      toast.info(`Moved "${folder.name}" to Recycle Bin.`, { sound: false });
    } catch (err: unknown) {
      toast.error(err instanceof Error ? err.message : 'Failed to delete folder.');
    }
  };

  const handleDeleteFile = async (file: FileItem) => {
    setActiveMenuId(null);
    const ok = await confirmDialog({
      title: `Move "${file.filename}" to trash?`,
      description: 'This file will remain recoverable in the Recycle Bin until permanently purged.',
      confirmLabel: 'Move to Trash',
      tone: 'danger',
    });
    if (!ok) return;
    try {
      await deleteFileMut.mutateAsync(file.id);
      toast.info(`Moved "${file.filename}" to Recycle Bin.`, { sound: false });
    } catch (err: unknown) {
      toast.error(err instanceof Error ? err.message : 'Failed to move file to trash.');
    }
  };

  const toggleSelectFolder = (folderId: number) => {
    setSelectedFolderIds((prev) => {
      const exists = prev.includes(folderId);
      playSound(exists ? 'toggleOff' : 'toggleOn');
      return exists ? prev.filter((id) => id !== folderId) : [...prev, folderId];
    });
  };

  const totalSelectableCount = currentSubfolders.length + filteredFiles.length;
  const totalSelectedCount = selectedFolderIds.length + selectedFileIds.length;
  const isAllSelected = totalSelectableCount > 0 && totalSelectedCount === totalSelectableCount;

  const handleToggleSelectAll = () => {
    if (isAllSelected) {
      playSound('toggleOff');
      handleClearSelection();
    } else {
      playSound('toggleOn');
      setSelectedFolderIds(currentSubfolders.map((f) => f.id));
      selectAllFiles(filteredFiles.map((f) => f.id));
    }
  };

  const handleBulkDelete = async () => {
    const total = selectedFolderIds.length + selectedFileIds.length;
    const ok = await confirmDialog({
      title: `Move ${total} item${total > 1 ? 's' : ''} to trash?`,
      description: 'Selected folders and files will be moved to the Recycle Bin and can be restored by any family member.',
      confirmLabel: `Trash ${total} Item${total > 1 ? 's' : ''}`,
      tone: 'danger',
    });
    if (!ok) return;

    try {
      for (const folderId of selectedFolderIds) {
        await deleteFolderMut.mutateAsync(folderId);
      }
      for (const fileId of selectedFileIds) {
        await deleteFileMut.mutateAsync(fileId);
      }
      handleClearSelection();
      toast.info(`Moved ${total} item${total > 1 ? 's' : ''} to Recycle Bin.`, { sound: false });
    } catch (err: unknown) {
      toast.error(err instanceof Error ? err.message : 'Failed to delete selected items.');
    }
  };

  const openFilePreview = (file: FileItem) => {
    playSound('preview');
    setActivePreviewFile(file);
  };

  const renderFolderMenu = (folder: Folder, isMenuOpen: boolean) => (
    <AnimatePresence>
      {isMenuOpen && (
        <motion.div
          className="dropdown-menu show"
          variants={dropdownVariants}
          initial="initial"
          animate="animate"
          exit="exit"
          onClick={(e) => e.stopPropagation()}
        >
          <button
            type="button"
            className="dropdown-item"
            onClick={() => {
              playSound('modalOpen');
              setRenamingItem({ id: folder.id, name: folder.name, type: 'folder' });
              setRenameValue(folder.name);
              setActiveMenuId(null);
            }}
          >
            <i className="fas fa-edit" aria-hidden="true" /> Rename
          </button>
          <button
            type="button"
            className="dropdown-item"
            onClick={() => {
              playSound('modalOpen');
              setMovingItem({ id: folder.id, name: folder.name, type: 'folder' });
              setDestinationFolderId(null);
              setActiveMenuId(null);
            }}
          >
            <i className="fas fa-arrows-alt" aria-hidden="true" /> Move
          </button>
          <button
            type="button"
            className="dropdown-item danger"
            onClick={() => handleDeleteFolder(folder)}
          >
            <i className="fas fa-trash-alt" aria-hidden="true" /> Move to Trash
          </button>
        </motion.div>
      )}
    </AnimatePresence>
  );

  const renderFileMenu = (file: FileItem, isMenuOpen: boolean) => (
    <AnimatePresence>
      {isMenuOpen && (
        <motion.div
          className="dropdown-menu show"
          variants={dropdownVariants}
          initial="initial"
          animate="animate"
          exit="exit"
          onClick={(e) => e.stopPropagation()}
        >
          <a
            href={api.files.getDownloadUrl(file.id, file.preview_token)}
            download={api.helpers.ensureFilenameWithExtension(file.filename, file.file_type)}
            className="dropdown-item"
            onClick={(e) => {
              e.stopPropagation();
              playSound('tap');
            }}
          >
            <i className="fas fa-download" aria-hidden="true" /> Download
          </a>
          <button
            type="button"
            className="dropdown-item"
            onClick={() => {
              playSound('modalOpen');
              setActiveShareFile(file);
              setActiveMenuId(null);
            }}
          >
            <i className="fas fa-share-alt" aria-hidden="true" /> Share
          </button>
          <button
            type="button"
            className="dropdown-item"
            onClick={() => {
              playSound('modalOpen');
              setRenamingItem({ id: file.id, name: file.filename, type: 'file' });
              setRenameValue(file.filename);
              setActiveMenuId(null);
            }}
          >
            <i className="fas fa-edit" aria-hidden="true" /> Rename
          </button>
          <button
            type="button"
            className="dropdown-item"
            onClick={() => {
              playSound('modalOpen');
              setMovingItem({ id: file.id, name: file.filename, type: 'file' });
              setDestinationFolderId(currentFolderId);
              setActiveMenuId(null);
            }}
          >
            <i className="fas fa-arrows-alt" aria-hidden="true" /> Move
          </button>
          <button
            type="button"
            className="dropdown-item danger"
            onClick={() => handleDeleteFile(file)}
          >
            <i className="fas fa-trash-alt" aria-hidden="true" /> Move to Trash
          </button>
        </motion.div>
      )}
    </AnimatePresence>
  );

  const canThumb = (file: FileItem) =>
    file.file_type?.toLowerCase().startsWith('image/') ||
    /\.(jpg|jpeg|png|webp|gif|svg)$/i.test(file.filename) ||
    file.file_type === 'application/pdf' ||
    file.filename.toLowerCase().endsWith('.pdf');

  return (
    <div
      className="relative"
      onDragOver={(e) => {
        e.preventDefault();
        setIsDragOver(true);
      }}
      onDragLeave={(e) => {
        if (e.currentTarget === e.target) setIsDragOver(false);
      }}
      onDrop={handleDrop}
    >
      {/* Content Header */}
      <div className="content-header">
        <div>
          <h1 className="page-title">Shared Vault</h1>
          <p className="page-subtitle">Your family&apos;s organized document and keepsake archive.</p>
        </div>
        <div className="toolbar-actions">
          <input
            type="file"
            id="file-picker"
            ref={fileInputRef}
            multiple
            style={{ display: 'none' }}
            onChange={handleFileUpload}
          />
          <button
            className="btn btn-secondary"
            id="btn-new-folder"
            type="button"
            onClick={() => {
              playSound('modalOpen');
              setIsNewFolderOpen(true);
            }}
          >
            <i className="fas fa-folder-plus" aria-hidden="true" />
            <span>New Folder</span>
          </button>
          <button
            className="btn btn-primary"
            id="btn-upload-file"
            type="button"
            onClick={() => {
              playSound('tap');
              fileInputRef.current?.click();
            }}
          >
            <i className="fas fa-cloud-upload-alt" aria-hidden="true" />
            <span>Upload File</span>
          </button>
        </div>
      </div>

      {/* Drag & Drop Overlay */}
      <AnimatePresence>
        {isDragOver && (
          <motion.div
            id="drag-overlay"
            initial={{ opacity: 0 }}
            animate={{ opacity: 1 }}
            exit={{ opacity: 0 }}
          >
            <motion.div
              className="drag-overlay-box"
              initial={{ scale: 0.96 }}
              animate={{ scale: 1 }}
              transition={springs.snappy}
            >
              <i className="fas fa-cloud-upload-alt" style={{ fontSize: '3.25rem', color: '#60A5FA', marginBottom: '0.75rem', display: 'block' }} aria-hidden="true" />
              <h2 style={{ fontFamily: 'var(--font-display)', fontWeight: 700, fontSize: '1.35rem', color: '#FFFFFF' }}>
                Drop files to upload
              </h2>
              <p style={{ color: 'rgba(241, 245, 249, 0.8)', fontSize: '0.88rem', marginTop: '0.25rem' }}>
                Destination: {currentFolder?.name || 'Root Vault'}
              </p>
            </motion.div>
          </motion.div>
        )}
      </AnimatePresence>

      {/* Main Explorer Surface */}
      <div id="explorer-container" className="explorer-container">
        <div className="browser-toolbar">
          <nav className="browser-breadcrumbs" id="breadcrumbs" aria-label="Folder breadcrumbs">
            {getBreadcrumbs().map((b, idx, arr) =>
              idx === arr.length - 1 ? (
                <span key={b.id ?? 'root'} className="breadcrumb-current">
                  {b.name}
                </span>
              ) : (
                <span key={b.id ?? 'root'} style={{ display: 'inline-flex', alignItems: 'center', gap: '0.35rem' }}>
                  <a
                    href={`#/vault${b.id ? `?folder_id=${b.id}` : ''}`}
                    className="breadcrumb-link"
                    onClick={(e) => {
                      e.preventDefault();
                      playSound('nav');
                      setCurrentFolderId(b.id);
                      handleClearSelection();
                    }}
                  >
                    {b.name}
                  </a>
                  <span className="breadcrumb-separator" aria-hidden="true">
                    <i className="fas fa-chevron-right" style={{ fontSize: '0.68rem' }} />
                  </span>
                </span>
              )
            )}
          </nav>

          <div className="browser-controls">
            <div className="search-input-wrapper">
              <i className="fas fa-search" aria-hidden="true" />
              <input
                type="search"
                id="vault-search"
                className="form-control"
                placeholder="Search files..."
                aria-label="Search files in current folder"
                value={searchQuery}
                onChange={(e) => setSearchQuery(e.target.value)}
              />
            </div>

            <select
              id="filter-type"
              className="form-control vault-filter-select"
              aria-label="Filter by format"
              value={selectedCategory || ''}
              onChange={(e) => {
                playSound('tap');
                setSelectedCategory(e.target.value || null);
              }}
            >
              <option value="">All Formats</option>
              <option value="video">Videos</option>
              <option value="pdf">PDF Documents</option>
              <option value="image">Images</option>
              <option value="document">Word Docs</option>
              <option value="sheet">Spreadsheets</option>
              <option value="text">Text Files</option>
            </select>

            <div className="view-toggle-group" role="group" aria-label="View layout">
              <button
                type="button"
                className={`view-toggle-btn ${viewMode === 'grid' ? 'active' : ''}`}
                id="toggle-grid"
                aria-label="Grid View"
                aria-pressed={viewMode === 'grid'}
                onClick={() => {
                  if (viewMode !== 'grid') {
                    playSound('toggleOn');
                    setViewMode('grid');
                  }
                }}
              >
                {viewMode === 'grid' && (
                  <motion.span layoutId="vault-view-pill" className="view-toggle-active-bg" transition={springs.snappy} />
                )}
                <i className="fas fa-th-large" aria-hidden="true" />
              </button>
              <button
                type="button"
                className={`view-toggle-btn ${viewMode === 'list' ? 'active' : ''}`}
                id="toggle-list"
                aria-label="List View"
                aria-pressed={viewMode === 'list'}
                onClick={() => {
                  if (viewMode !== 'list') {
                    playSound('toggleOff');
                    setViewMode('list');
                  }
                }}
              >
                {viewMode === 'list' && (
                  <motion.span layoutId="vault-view-pill" className="view-toggle-active-bg" transition={springs.snappy} />
                )}
                <i className="fas fa-list" aria-hidden="true" />
              </button>
            </div>

            <label
              className="fd-select-checkbox-container"
              style={{ marginLeft: '0.2rem', marginRight: 0 }}
              title="Select all items in folder"
            >
              <input
                type="checkbox"
                id="select-all-checkbox"
                checked={isAllSelected}
                onChange={handleToggleSelectAll}
              />
              <span className="fd-select-checkmark" />
            </label>
          </div>
        </div>

        {/* Explorer Items */}
        <div
          id="items-wrapper"
          className={viewMode === 'grid' ? 'items-grid' : 'items-list'}
          style={{ minHeight: '340px' }}
        >
          {currentSubfolders.length === 0 && filteredFiles.length === 0 ? (
            <div
              id="explorer-empty"
              className="empty-state famdoc-card"
              style={{ gridColumn: '1 / -1', width: '100%', minHeight: '340px', borderStyle: 'dashed' }}
            >
              <i className="fas fa-folder-open empty-state-icon" aria-hidden="true" />
              <h3 className="empty-state-title">
                {searchQuery || selectedCategory ? 'No matching files' : 'This folder is empty'}
              </h3>
              <p className="empty-state-text">
                {searchQuery || selectedCategory
                  ? 'Try adjusting your search or clearing the format filter.'
                  : 'Drag and drop files here, or upload documents to preserve them in your family vault.'}
              </p>
              {!searchQuery && !selectedCategory && (
                <button
                  type="button"
                  className="btn btn-primary btn-sm"
                  style={{ marginTop: '0.5rem' }}
                  onClick={() => {
                    playSound('tap');
                    fileInputRef.current?.click();
                  }}
                >
                  <i className="fas fa-cloud-upload-alt" aria-hidden="true" />
                  <span>Upload your first file</span>
                </button>
              )}
            </div>
          ) : (
            <>
              {/* Folders */}
              {currentSubfolders.map((folder, index) => {
                const isSelected = selectedFolderIds.includes(folder.id);
                const isMenuOpen = activeMenuId === `folder-${folder.id}`;
                const openFolder = () => {
                  playSound('nav');
                  setCurrentFolderId(folder.id);
                  handleClearSelection();
                };

                if (viewMode === 'list') {
                  return (
                    <div
                      key={`folder-${folder.id}`}
                      role="button"
                      tabIndex={0}
                      className={`vault-item fd-fade-up fd-stagger ${isSelected ? 'selected' : ''} ${isMenuOpen ? 'dropdown-open' : ''}`}
                      style={{ '--fd-delay': `${Math.min(index * 0.025, 0.16)}s` } as React.CSSProperties}
                      onClick={openFolder}
                      onKeyDown={(e) => {
                        if (e.key === 'Enter' || e.key === ' ') {
                          e.preventDefault();
                          openFolder();
                        }
                      }}
                    >
                      <label
                        className="fd-select-checkbox-container"
                        style={{ marginRight: 0 }}
                        onClick={(e) => e.stopPropagation()}
                      >
                        <input
                          type="checkbox"
                          className="item-select-checkbox"
                          checked={isSelected}
                          onChange={() => toggleSelectFolder(folder.id)}
                        />
                        <span className="fd-select-checkmark" />
                      </label>
                      <i className="item-icon folder fas fa-folder" aria-hidden="true" />
                      <div className="item-details">
                        <div className="item-name" title={folder.name}>{folder.name}</div>
                        <div className="item-meta-size">{folder.file_count ?? 0} files</div>
                        <div className="item-meta-date">{api.helpers.formatDate(folder.last_modified).split(',')[0]}</div>
                        <div className="item-meta-uploader">Folder</div>
                      </div>
                      <button
                        type="button"
                        className="item-actions-trigger"
                        data-action="toggle-dropdown"
                        aria-label={`Actions for ${folder.name}`}
                        onClick={(e) => {
                          e.stopPropagation();
                          playSound('tap');
                          setActiveMenuId(isMenuOpen ? null : `folder-${folder.id}`);
                        }}
                      >
                        <i className="fas fa-ellipsis-v" aria-hidden="true" />
                      </button>
                      {renderFolderMenu(folder, isMenuOpen)}
                    </div>
                  );
                }

                return (
                  <div
                    key={`folder-${folder.id}`}
                    role="button"
                    tabIndex={0}
                    className={`vault-item fd-fade-up fd-stagger ${isSelected ? 'selected' : ''} ${isMenuOpen ? 'dropdown-open' : ''}`}
                    style={{ '--fd-delay': `${Math.min(index * 0.025, 0.16)}s` } as React.CSSProperties}
                    onClick={openFolder}
                    onKeyDown={(e) => {
                      if (e.key === 'Enter' || e.key === ' ') {
                        e.preventDefault();
                        openFolder();
                      }
                    }}
                  >
                    <label className="fd-select-checkbox-container" onClick={(e) => e.stopPropagation()}>
                      <input
                        type="checkbox"
                        className="item-select-checkbox"
                        checked={isSelected}
                        onChange={() => toggleSelectFolder(folder.id)}
                      />
                      <span className="fd-select-checkmark" />
                    </label>
                    <div className="item-preview-area">
                      <i className="item-icon folder fas fa-folder" aria-hidden="true" />
                    </div>
                    <div className="item-footer">
                      <div className="item-details">
                        <div className="item-name" title={folder.name}>{folder.name}</div>
                        <div className="item-meta">{folder.file_count ?? 0} files</div>
                      </div>
                      <button
                        type="button"
                        className="item-actions-trigger"
                        data-action="toggle-dropdown"
                        aria-label={`Actions for ${folder.name}`}
                        onClick={(e) => {
                          e.stopPropagation();
                          playSound('tap');
                          setActiveMenuId(isMenuOpen ? null : `folder-${folder.id}`);
                        }}
                      >
                        <i className="fas fa-ellipsis-v" aria-hidden="true" />
                      </button>
                      {renderFolderMenu(folder, isMenuOpen)}
                    </div>
                  </div>
                );
              })}

              {/* Files */}
              {filteredFiles.map((file, index) => {
                const isSelected = selectedFileIds.includes(file.id);
                const isMenuOpen = activeMenuId === `file-${file.id}`;
                const iconClass = api.helpers.getFileIconClass(file.filename, file.file_type);
                const delay = `${Math.min((currentSubfolders.length + index) * 0.025, 0.16)}s`;

                if (viewMode === 'list') {
                  return (
                    <div
                      key={`file-${file.id}`}
                      role="button"
                      tabIndex={0}
                      className={`vault-item fd-fade-up fd-stagger ${isSelected ? 'selected' : ''} ${isMenuOpen ? 'dropdown-open' : ''}`}
                      style={{ '--fd-delay': delay } as React.CSSProperties}
                      onClick={() => openFilePreview(file)}
                      onKeyDown={(e) => {
                        if (e.key === 'Enter' || e.key === ' ') {
                          e.preventDefault();
                          openFilePreview(file);
                        }
                      }}
                    >
                      <label
                        className="fd-select-checkbox-container"
                        style={{ marginRight: 0 }}
                        onClick={(e) => e.stopPropagation()}
                      >
                        <input
                          type="checkbox"
                          className="item-select-checkbox"
                          checked={isSelected}
                          onChange={() => {
                            playSound(isSelected ? 'toggleOff' : 'toggleOn');
                            toggleSelectFile(file.id);
                          }}
                        />
                        <span className="fd-select-checkmark" />
                      </label>
                      <div className="thumbnail-wrapper">
                        <i className={`item-icon ${iconClass} thumbnail-fallback`} aria-hidden="true" />
                        {canThumb(file) && (
                          <img
                            className="item-icon item-thumbnail"
                            src={api.files.getPreviewUrl(file.id, file.preview_token, true)}
                            alt=""
                            loading="lazy"
                            onLoad={(e) => {
                              e.currentTarget.classList.add('loaded');
                              const fallback = e.currentTarget.parentElement?.querySelector('.thumbnail-fallback') as HTMLElement | null;
                              if (fallback) fallback.style.opacity = '0';
                            }}
                            onError={(e) => {
                              e.currentTarget.style.display = 'none';
                              const fallback = e.currentTarget.parentElement?.querySelector('.thumbnail-fallback') as HTMLElement | null;
                              if (fallback) fallback.style.opacity = '1';
                            }}
                          />
                        )}
                      </div>
                      <div className="item-details">
                        <div className="item-name" title={file.filename} style={{ display: 'flex', alignItems: 'center', gap: '0.45rem' }}>
                          <span style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>{file.filename}</span>
                          <span className="file-format-pill">{api.helpers.getFileFormatLabel(file.filename, file.file_type)}</span>
                        </div>
                        <div className="item-meta-size">{api.helpers.formatBytes(file.file_size ?? file.size_bytes ?? 0)}</div>
                        <div className="item-meta-date">{api.helpers.formatDate(file.created_at ?? file.upload_date).split(',')[0]}</div>
                        <div className="item-meta-uploader">Document</div>
                      </div>
                      <button
                        type="button"
                        className="item-actions-trigger"
                        data-action="toggle-dropdown"
                        aria-label={`Actions for ${file.filename}`}
                        onClick={(e) => {
                          e.stopPropagation();
                          playSound('tap');
                          setActiveMenuId(isMenuOpen ? null : `file-${file.id}`);
                        }}
                      >
                        <i className="fas fa-ellipsis-v" aria-hidden="true" />
                      </button>
                      {renderFileMenu(file, isMenuOpen)}
                    </div>
                  );
                }

                return (
                  <div
                    key={`file-${file.id}`}
                    role="button"
                    tabIndex={0}
                    className={`vault-item fd-fade-up fd-stagger ${isSelected ? 'selected' : ''} ${isMenuOpen ? 'dropdown-open' : ''}`}
                    style={{ '--fd-delay': delay } as React.CSSProperties}
                    onClick={() => openFilePreview(file)}
                    onKeyDown={(e) => {
                      if (e.key === 'Enter' || e.key === ' ') {
                        e.preventDefault();
                        openFilePreview(file);
                      }
                    }}
                  >
                    <label className="fd-select-checkbox-container" onClick={(e) => e.stopPropagation()}>
                      <input
                        type="checkbox"
                        className="item-select-checkbox"
                        checked={isSelected}
                        onChange={() => {
                          playSound(isSelected ? 'toggleOff' : 'toggleOn');
                          toggleSelectFile(file.id);
                        }}
                      />
                      <span className="fd-select-checkmark" />
                    </label>
                    <div className="item-preview-area">
                      <div className="thumbnail-wrapper">
                        <i className={`item-icon ${iconClass} thumbnail-fallback`} aria-hidden="true" />
                        {canThumb(file) && (
                          <img
                            className="item-icon item-thumbnail"
                            src={api.files.getPreviewUrl(file.id, file.preview_token, true)}
                            alt=""
                            loading="lazy"
                            onLoad={(e) => {
                              e.currentTarget.classList.add('loaded');
                              const fallback = e.currentTarget.parentElement?.querySelector('.thumbnail-fallback') as HTMLElement | null;
                              if (fallback) fallback.style.opacity = '0';
                            }}
                            onError={(e) => {
                              e.currentTarget.style.display = 'none';
                              const fallback = e.currentTarget.parentElement?.querySelector('.thumbnail-fallback') as HTMLElement | null;
                              if (fallback) fallback.style.opacity = '1';
                            }}
                          />
                        )}
                      </div>
                    </div>
                    <div className="item-footer">
                      <div className="item-details">
                        <div className="item-name" title={file.filename} style={{ display: 'flex', alignItems: 'center', gap: '0.35rem' }}>
                          <span style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>{file.filename}</span>
                          <span className="file-format-pill">{api.helpers.getFileFormatLabel(file.filename, file.file_type)}</span>
                        </div>
                        <div className="item-meta">{api.helpers.formatBytes(file.file_size ?? file.size_bytes ?? 0)}</div>
                      </div>
                      <button
                        type="button"
                        className="item-actions-trigger"
                        data-action="toggle-dropdown"
                        aria-label={`Actions for ${file.filename}`}
                        onClick={(e) => {
                          e.stopPropagation();
                          playSound('tap');
                          setActiveMenuId(isMenuOpen ? null : `file-${file.id}`);
                        }}
                      >
                        <i className="fas fa-ellipsis-v" aria-hidden="true" />
                      </button>
                      {renderFileMenu(file, isMenuOpen)}
                    </div>
                  </div>
                );
              })}
            </>
          )}
        </div>
      </div>

      {/* Bulk Actions Bar */}
      <AnimatePresence>
        {totalSelectedCount > 0 && (
          <motion.div
            id="bulk-actions-bar"
            className="bulk-actions-bar"
            initial={{ opacity: 0, y: 24, x: '-50%' }}
            animate={{ opacity: 1, y: 0, x: '-50%' }}
            exit={{ opacity: 0, y: 24, x: '-50%' }}
            transition={springs.gentle}
          >
            <div className="bulk-selected-count">
              <span id="bulk-selected-text">
                {totalSelectedCount} item{totalSelectedCount > 1 ? 's' : ''} selected
              </span>
            </div>
            <div className="bulk-action-buttons">
              <button
                type="button"
                className="btn btn-secondary"
                id="bulk-clear-btn"
                onClick={() => {
                  playSound('tap');
                  handleClearSelection();
                }}
              >
                <i className="fas fa-times" aria-hidden="true" /> Cancel
              </button>
              <button
                type="button"
                className="btn btn-secondary"
                id="bulk-move-btn"
                onClick={() => {
                  playSound('modalOpen');
                  setBulkDestinationFolderId(null);
                  setIsBulkMoveOpen(true);
                }}
              >
                <i className="fas fa-arrows-alt" aria-hidden="true" /> Move
              </button>
              <button
                type="button"
                className="btn btn-danger"
                id="bulk-delete-btn"
                onClick={handleBulkDelete}
              >
                <i className="fas fa-trash-alt" aria-hidden="true" /> Trash
              </button>
            </div>
          </motion.div>
        )}
      </AnimatePresence>

      {/* Mobile Floating Action Button */}
      <div className="mobile-fab-container">
        <button
          type="button"
          className={`fab-btn ${mobileFabOpen ? 'active' : ''}`}
          id="mobile-fab"
          aria-label="Add new item"
          aria-expanded={mobileFabOpen}
          onClick={() => {
            playSound(mobileFabOpen ? 'toggleOff' : 'toggleOn');
            setMobileFabOpen(!mobileFabOpen);
          }}
          style={{ transform: mobileFabOpen ? 'rotate(45deg)' : 'rotate(0deg)' }}
        >
          <i className="fas fa-plus" aria-hidden="true" />
        </button>
        <AnimatePresence>
          {mobileFabOpen && (
            <motion.div
              className="fab-menu"
              id="fab-menu"
              initial={{ opacity: 0, scale: 0.92, y: 8 }}
              animate={{ opacity: 1, scale: 1, y: 0 }}
              exit={{ opacity: 0, scale: 0.92, y: 8 }}
              transition={springs.snappy}
            >
              <button
                type="button"
                className="fab-menu-item"
                id="fab-upload-file"
                onClick={() => {
                  playSound('tap');
                  fileInputRef.current?.click();
                  setMobileFabOpen(false);
                }}
              >
                <span>Upload File</span>
                <i className="fas fa-cloud-upload-alt" aria-hidden="true" />
              </button>
              <button
                type="button"
                className="fab-menu-item"
                id="fab-new-folder"
                onClick={() => {
                  playSound('modalOpen');
                  setIsNewFolderOpen(true);
                  setMobileFabOpen(false);
                }}
              >
                <span>New Folder</span>
                <i className="fas fa-folder-plus" aria-hidden="true" />
              </button>
            </motion.div>
          )}
        </AnimatePresence>
      </div>

      {/* Create Folder Modal */}
      <AnimatePresence>
        {isNewFolderOpen && (
          <motion.div
            id="modal-create-folder"
            className="modal-overlay"
            variants={modalBackdropVariants}
            initial="initial"
            animate="animate"
            exit="exit"
            onClick={() => {
              playSound('modalClose');
              setIsNewFolderOpen(false);
            }}
          >
            <motion.div
              className="famdoc-modal"
              role="dialog"
              aria-modal="true"
              aria-labelledby="create-folder-title"
              variants={modalDialogVariants}
              initial="initial"
              animate="animate"
              exit="exit"
              onClick={(e) => e.stopPropagation()}
            >
              <div className="modal-header">
                <h3 id="create-folder-title" className="modal-title">Create Folder</h3>
                <button
                  type="button"
                  className="modal-close"
                  aria-label="Close modal"
                  onClick={() => {
                    playSound('modalClose');
                    setIsNewFolderOpen(false);
                  }}
                >
                  <i className="fas fa-times" aria-hidden="true" />
                </button>
              </div>
              <form id="form-create-folder" onSubmit={handleCreateFolder}>
                <div className="modal-body">
                  <div className="form-group" style={{ marginBottom: 0 }}>
                    <label htmlFor="new-folder-name" className="form-label">Folder Name</label>
                    <input
                      type="text"
                      id="new-folder-name"
                      className="form-control"
                      placeholder="e.g. Tax Receipts"
                      value={newFolderName}
                      onChange={(e) => setNewFolderName(e.target.value)}
                      required
                      autoFocus
                      maxLength={50}
                    />
                  </div>
                </div>
                <div className="modal-footer">
                  <button
                    type="button"
                    className="btn btn-secondary"
                    onClick={() => {
                      playSound('modalClose');
                      setIsNewFolderOpen(false);
                    }}
                  >
                    Cancel
                  </button>
                  <button type="submit" className="btn btn-primary">Create Folder</button>
                </div>
              </form>
            </motion.div>
          </motion.div>
        )}
      </AnimatePresence>

      {/* Rename Modal */}
      <AnimatePresence>
        {renamingItem && (
          <motion.div
            id="modal-rename"
            className="modal-overlay"
            variants={modalBackdropVariants}
            initial="initial"
            animate="animate"
            exit="exit"
            onClick={() => {
              playSound('modalClose');
              setRenamingItem(null);
            }}
          >
            <motion.div
              className="famdoc-modal"
              role="dialog"
              aria-modal="true"
              aria-labelledby="rename-modal-title"
              variants={modalDialogVariants}
              initial="initial"
              animate="animate"
              exit="exit"
              onClick={(e) => e.stopPropagation()}
            >
              <div className="modal-header">
                <h3 id="rename-modal-title" className="modal-title">
                  Rename {renamingItem.type === 'folder' ? 'Folder' : 'File'}
                </h3>
                <button
                  type="button"
                  className="modal-close"
                  aria-label="Close modal"
                  onClick={() => {
                    playSound('modalClose');
                    setRenamingItem(null);
                  }}
                >
                  <i className="fas fa-times" aria-hidden="true" />
                </button>
              </div>
              <form id="form-rename" onSubmit={handleRename}>
                <div className="modal-body">
                  <div className="form-group" style={{ marginBottom: 0 }}>
                    <label htmlFor="rename-input" className="form-label">New Name</label>
                    <input
                      type="text"
                      id="rename-input"
                      className="form-control"
                      value={renameValue}
                      onChange={(e) => setRenameValue(e.target.value)}
                      required
                      autoFocus
                      maxLength={100}
                    />
                  </div>
                </div>
                <div className="modal-footer">
                  <button
                    type="button"
                    className="btn btn-secondary"
                    onClick={() => {
                      playSound('modalClose');
                      setRenamingItem(null);
                    }}
                  >
                    Cancel
                  </button>
                  <button type="submit" className="btn btn-primary">Save Name</button>
                </div>
              </form>
            </motion.div>
          </motion.div>
        )}
      </AnimatePresence>

      {/* Move Modal */}
      <AnimatePresence>
        {movingItem && (
          <motion.div
            id="modal-move"
            className="modal-overlay"
            variants={modalBackdropVariants}
            initial="initial"
            animate="animate"
            exit="exit"
            onClick={() => {
              playSound('modalClose');
              setMovingItem(null);
            }}
          >
            <motion.div
              className="famdoc-modal"
              role="dialog"
              aria-modal="true"
              aria-labelledby="move-modal-title"
              variants={modalDialogVariants}
              initial="initial"
              animate="animate"
              exit="exit"
              style={{ maxWidth: '440px' }}
              onClick={(e) => e.stopPropagation()}
            >
              <div className="modal-header">
                <h3 id="move-modal-title" className="modal-title">
                  Move {movingItem.type === 'folder' ? 'Folder' : 'File'}
                </h3>
                <button
                  type="button"
                  className="modal-close"
                  aria-label="Close modal"
                  onClick={() => {
                    playSound('modalClose');
                    setMovingItem(null);
                  }}
                >
                  <i className="fas fa-times" aria-hidden="true" />
                </button>
              </div>
              <form onSubmit={handleMoveSubmit}>
                <div className="modal-body">
                  <p style={{ fontSize: '0.86rem', color: 'var(--text-ink-muted)', marginBottom: '1rem' }}>
                    Choose a destination for <strong style={{ color: 'var(--text-ink)' }}>{movingItem.name}</strong>:
                  </p>
                  <div className="form-group" style={{ marginBottom: 0 }}>
                    <label htmlFor="move-destination-select" className="form-label">Target Folder</label>
                    <select
                      id="move-destination-select"
                      className="form-control"
                      value={destinationFolderId === null ? '' : String(destinationFolderId)}
                      onChange={(e) => setDestinationFolderId(e.target.value ? Number(e.target.value) : null)}
                    >
                      <option value="">Root Vault (Home)</option>
                      {allFolders
                        .filter((f) => movingItem.type !== 'folder' || f.id !== movingItem.id)
                        .map((f) => (
                          <option key={f.id} value={f.id}>{f.name}</option>
                        ))}
                    </select>
                  </div>
                </div>
                <div className="modal-footer">
                  <button
                    type="button"
                    className="btn btn-secondary"
                    onClick={() => {
                      playSound('modalClose');
                      setMovingItem(null);
                    }}
                  >
                    Cancel
                  </button>
                  <button type="submit" className="btn btn-primary">Move Here</button>
                </div>
              </form>
            </motion.div>
          </motion.div>
        )}
      </AnimatePresence>

      {/* Bulk Move Modal */}
      <AnimatePresence>
        {isBulkMoveOpen && (
          <motion.div
            id="modal-bulk-move"
            className="modal-overlay"
            variants={modalBackdropVariants}
            initial="initial"
            animate="animate"
            exit="exit"
            onClick={() => {
              playSound('modalClose');
              setIsBulkMoveOpen(false);
            }}
          >
            <motion.div
              className="famdoc-modal"
              role="dialog"
              aria-modal="true"
              aria-labelledby="bulk-move-title"
              variants={modalDialogVariants}
              initial="initial"
              animate="animate"
              exit="exit"
              style={{ maxWidth: '440px' }}
              onClick={(e) => e.stopPropagation()}
            >
              <div className="modal-header">
                <h3 id="bulk-move-title" className="modal-title">Move Selected Items</h3>
                <button
                  type="button"
                  className="modal-close"
                  aria-label="Close modal"
                  onClick={() => {
                    playSound('modalClose');
                    setIsBulkMoveOpen(false);
                  }}
                >
                  <i className="fas fa-times" aria-hidden="true" />
                </button>
              </div>
              <form onSubmit={handleBulkMoveSubmit}>
                <div className="modal-body">
                  <p style={{ fontSize: '0.86rem', color: 'var(--text-ink-muted)', marginBottom: '1rem' }}>
                    Move <strong style={{ color: 'var(--text-ink)' }}>{totalSelectedCount}</strong> selected items to:
                  </p>
                  <div className="form-group" style={{ marginBottom: 0 }}>
                    <label htmlFor="bulk-move-destination-select" className="form-label">Target Folder</label>
                    <select
                      id="bulk-move-destination-select"
                      className="form-control"
                      value={bulkDestinationFolderId === null ? '' : String(bulkDestinationFolderId)}
                      onChange={(e) => setBulkDestinationFolderId(e.target.value ? Number(e.target.value) : null)}
                    >
                      <option value="">Root Vault (Home)</option>
                      {allFolders
                        .filter((f) => !selectedFolderIds.includes(f.id))
                        .map((f) => (
                          <option key={f.id} value={f.id}>{f.name}</option>
                        ))}
                    </select>
                  </div>
                </div>
                <div className="modal-footer">
                  <button
                    type="button"
                    className="btn btn-secondary"
                    onClick={() => {
                      playSound('modalClose');
                      setIsBulkMoveOpen(false);
                    }}
                  >
                    Cancel
                  </button>
                  <button type="submit" className="btn btn-primary">Move All</button>
                </div>
              </form>
            </motion.div>
          </motion.div>
        )}
      </AnimatePresence>

      {/* Share Link Modal */}
      <AnimatePresence>
        {activeShareFile && (
          <motion.div
            id="modal-share"
            className="modal-overlay"
            variants={modalBackdropVariants}
            initial="initial"
            animate="animate"
            exit="exit"
            onClick={() => {
              playSound('modalClose');
              setActiveShareFile(null);
            }}
          >
            <motion.div
              className="famdoc-modal"
              role="dialog"
              aria-modal="true"
              aria-labelledby="share-modal-title"
              variants={modalDialogVariants}
              initial="initial"
              animate="animate"
              exit="exit"
              style={{ maxWidth: '520px' }}
              onClick={(e) => e.stopPropagation()}
            >
              <div className="modal-header">
                <h3 id="share-modal-title" className="modal-title">Share Vault Item</h3>
                <button
                  type="button"
                  className="modal-close"
                  aria-label="Close modal"
                  onClick={() => {
                    playSound('modalClose');
                    setActiveShareFile(null);
                  }}
                >
                  <i className="fas fa-times" aria-hidden="true" />
                </button>
              </div>
              <div className="modal-body">
                <h4 id="share-filename" style={{ fontFamily: 'var(--font-display)', fontSize: '1.02rem', marginBottom: '1rem', wordBreak: 'break-word' }}>
                  {activeShareFile.filename}
                </h4>
                <p style={{ fontSize: '0.8rem', fontWeight: 600, color: 'var(--text-ink-muted)', marginBottom: '0.4rem' }}>
                  Direct Download Link
                </p>
                <div
                  style={{
                    padding: '0.7rem 0.9rem',
                    borderRadius: 'var(--radius-md)',
                    background: 'var(--surface-paper-tint)',
                    border: '1px solid var(--border-paper)',
                    fontFamily: 'var(--font-mono)',
                    fontSize: '0.78rem',
                    wordBreak: 'break-all',
                    marginBottom: '1rem',
                    userSelect: 'all',
                  }}
                >
                  {api.files.getDownloadUrl(activeShareFile.id, activeShareFile.preview_token)}
                </div>
                <button
                  type="button"
                  className="btn btn-primary"
                  style={{ width: '100%' }}
                  onClick={() => {
                    navigator.clipboard.writeText(api.files.getDownloadUrl(activeShareFile.id, activeShareFile.preview_token));
                    toast.success('Download link copied to clipboard.', { sound: 'copy' });
                  }}
                >
                  <i className="fas fa-copy" aria-hidden="true" /> Copy Download Link
                </button>
              </div>
              <div className="modal-footer">
                <button
                  type="button"
                  className="btn btn-secondary"
                  onClick={() => {
                    playSound('modalClose');
                    setActiveShareFile(null);
                  }}
                >
                  Close
                </button>
              </div>
            </motion.div>
          </motion.div>
        )}
      </AnimatePresence>

      {/* Cinema Lightbox Preview Modal */}
      <AnimatePresence>
        {activePreviewFile && (
          <motion.div
            id="modal-preview"
            className="modal-overlay"
            variants={modalBackdropVariants}
            initial="initial"
            animate="animate"
            exit="exit"
            onClick={() => {
              playSound('modalClose');
              setActivePreviewFile(null);
            }}
          >
            <motion.div
              className="famdoc-modal preview-modal"
              role="dialog"
              aria-modal="true"
              aria-labelledby="preview-title"
              variants={modalDialogVariants}
              initial="initial"
              animate="animate"
              exit="exit"
              onClick={(e) => e.stopPropagation()}
            >
              <div className="modal-header">
                <div style={{ display: 'flex', alignItems: 'center', gap: '0.75rem', overflow: 'hidden', minWidth: 0, flex: 1, marginRight: '1rem' }}>
                  <i
                    className={`item-icon ${api.helpers.getFileIconClass(activePreviewFile.filename, activePreviewFile.file_type)}`}
                    style={{ fontSize: '1.2rem', flexShrink: 0 }}
                    aria-hidden="true"
                  />
                  <div style={{ overflow: 'hidden', minWidth: 0 }}>
                    <div style={{ display: 'flex', alignItems: 'center', gap: '0.5rem' }}>
                      <h3
                        className="modal-title"
                        id="preview-title"
                        style={{ whiteSpace: 'nowrap', overflow: 'hidden', textOverflow: 'ellipsis', margin: 0, fontSize: '0.96rem' }}
                        title={activePreviewFile.filename}
                      >
                        {activePreviewFile.filename}
                      </h3>
                      <span className="preview-badge">
                        {api.helpers.getFileFormatLabel(activePreviewFile.filename, activePreviewFile.file_type)}
                      </span>
                    </div>
                    <div style={{ fontSize: '0.74rem', color: '#94A3B8', marginTop: '0.14rem', fontVariantNumeric: 'tabular-nums' }}>
                      {api.helpers.formatBytes(activePreviewFile.file_size ?? activePreviewFile.size_bytes ?? 0)} &bull; {api.helpers.formatDate(activePreviewFile.created_at ?? activePreviewFile.upload_date)}
                    </div>
                  </div>
                </div>

                <div style={{ display: 'flex', gap: '0.45rem', alignItems: 'center', flexShrink: 0 }}>
                  <a
                    href={api.files.getPreviewUrl(activePreviewFile.id, activePreviewFile.preview_token)}
                    target="_blank"
                    rel="noopener noreferrer"
                    className="btn btn-secondary btn-sm"
                    title="Open in new tab"
                    onClick={() => playSound('tap')}
                  >
                    <i className="fas fa-external-link-alt" aria-hidden="true" />
                    <span className="hide-on-mobile">Open</span>
                  </a>
                  <a
                    href={api.files.getDownloadUrl(activePreviewFile.id, activePreviewFile.preview_token)}
                    download={api.helpers.ensureFilenameWithExtension(activePreviewFile.filename, activePreviewFile.file_type)}
                    id="preview-download-btn"
                    className="btn btn-primary btn-sm"
                    onClick={() => playSound('tap')}
                  >
                    <i className="fas fa-download" aria-hidden="true" />
                    <span>Download</span>
                  </a>
                  <button
                    type="button"
                    className="modal-close"
                    aria-label="Close preview"
                    onClick={() => {
                      playSound('modalClose');
                      setActivePreviewFile(null);
                    }}
                  >
                    <i className="fas fa-times" aria-hidden="true" />
                  </button>
                </div>
              </div>

              <div className="preview-body" id="preview-content-area">
                {hasPrevFile && (
                  <button
                    type="button"
                    className="preview-nav-btn preview-nav-prev"
                    aria-label="Previous file"
                    title="Previous file (Left Arrow)"
                    onClick={(e) => {
                      e.stopPropagation();
                      handlePrevFile();
                    }}
                  >
                    <i className="fas fa-chevron-left" aria-hidden="true" />
                  </button>
                )}

                {hasNextFile && (
                  <button
                    type="button"
                    className="preview-nav-btn preview-nav-next"
                    aria-label="Next file"
                    title="Next file (Right Arrow)"
                    onClick={(e) => {
                      e.stopPropagation();
                      handleNextFile();
                    }}
                  >
                    <i className="fas fa-chevron-right" aria-hidden="true" />
                  </button>
                )}

                {(activePreviewFile.file_type?.toLowerCase().includes('image') ||
                  /\.(jpg|jpeg|png|webp|gif|bmp|svg)$/i.test(activePreviewFile.filename)) ? (
                  <>
                    <div
                      style={{
                        width: '100%',
                        height: '100%',
                        display: 'flex',
                        alignItems: 'center',
                        justifyContent: 'center',
                        overflow: previewZoom > 1 ? 'auto' : 'hidden',
                      }}
                    >
                      <img
                        src={api.files.getPreviewUrl(activePreviewFile.id, activePreviewFile.preview_token)}
                        alt={activePreviewFile.filename}
                        className="preview-image"
                        style={{
                          transform: `scale(${previewZoom})`,
                          cursor: previewZoom === 1 ? 'zoom-in' : 'zoom-out',
                        }}
                        onClick={() => {
                          playSound('tap');
                          setPreviewZoom((z) => (z === 1 ? 1.75 : 1));
                        }}
                      />
                    </div>

                    <div className="preview-toolbar" onClick={(e) => e.stopPropagation()}>
                      <button
                        type="button"
                        className="preview-toolbar-btn"
                        aria-label="Zoom out"
                        title="Zoom Out (-)"
                        disabled={previewZoom <= 0.5}
                        onClick={() => {
                          playSound('tap');
                          setPreviewZoom((z) => Math.max(0.5, z - 0.25));
                        }}
                      >
                        <i className="fas fa-minus" aria-hidden="true" />
                      </button>
                      <span className="preview-zoom-label">{Math.round(previewZoom * 100)}%</span>
                      <button
                        type="button"
                        className="preview-toolbar-btn"
                        aria-label="Zoom in"
                        title="Zoom In (+)"
                        disabled={previewZoom >= 3}
                        onClick={() => {
                          playSound('tap');
                          setPreviewZoom((z) => Math.min(3, z + 0.25));
                        }}
                      >
                        <i className="fas fa-plus" aria-hidden="true" />
                      </button>
                      <button
                        type="button"
                        className="preview-toolbar-btn"
                        aria-label="Reset zoom"
                        title="Reset Zoom (0)"
                        onClick={() => {
                          playSound('tap');
                          setPreviewZoom(1);
                        }}
                      >
                        <i className="fas fa-redo-alt" aria-hidden="true" />
                      </button>
                    </div>
                  </>
                ) : (activePreviewFile.file_type?.toLowerCase().includes('video') ||
                     /\.(mp4|mkv|webm|mov|avi)$/i.test(activePreviewFile.filename)) ? (
                  <video
                    src={api.files.getPreviewUrl(activePreviewFile.id, activePreviewFile.preview_token)}
                    controls
                    autoPlay
                    className="preview-video"
                  />
                ) : (activePreviewFile.file_type?.toLowerCase().includes('pdf') ||
                     activePreviewFile.filename.toLowerCase().endsWith('.pdf')) ? (
                  <iframe
                    src={api.files.getPreviewUrl(activePreviewFile.id, activePreviewFile.preview_token)}
                    title={activePreviewFile.filename}
                    className="preview-frame"
                  />
                ) : (
                  <div style={{ padding: '3rem', textAlign: 'center', color: '#F1F5F9' }}>
                    <i
                      className={`item-icon ${api.helpers.getFileIconClass(
                        activePreviewFile.filename,
                        activePreviewFile.file_type
                      )}`}
                      style={{ fontSize: '3.25rem', marginBottom: '1rem', display: 'inline-block' }}
                      aria-hidden="true"
                    />
                    <h4 style={{ fontFamily: 'var(--font-display)', marginBottom: '0.45rem', color: '#FFFFFF' }}>
                      Preview unavailable for this format
                    </h4>
                    <p style={{ color: '#94A3B8', fontSize: '0.86rem', marginBottom: '1.5rem' }}>
                      {activePreviewFile.filename} ({api.helpers.formatBytes(activePreviewFile.file_size ?? activePreviewFile.size_bytes ?? 0)})
                    </p>
                    <a
                      href={api.files.getDownloadUrl(activePreviewFile.id, activePreviewFile.preview_token)}
                      download={api.helpers.ensureFilenameWithExtension(activePreviewFile.filename, activePreviewFile.file_type)}
                      className="btn btn-primary"
                      onClick={() => playSound('tap')}
                    >
                      <i className="fas fa-download" aria-hidden="true" /> Download File
                    </a>
                  </div>
                )}
              </div>
            </motion.div>
          </motion.div>
        )}
      </AnimatePresence>
    </div>
  );
}

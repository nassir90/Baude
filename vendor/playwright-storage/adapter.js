// Emission adaptation. Keep upstream TypeScript unchanged so updates remain reviewable.
class EmissionStorageScript extends StorageScript {
  _trySerialize(value) {
    // Always use the encoded form. It preserves cycles and object identity when
    // the snapshot crosses the JSON transport, including all falsy primitives.
    const encoded = serializeAsCallArgument(value, item => {
      if (item !== null && typeof item === 'object') {
        const tag = Object.prototype.toString.call(item);
        const supported = new Set(['[object Object]', '[object Array]', '[object Map]', '[object Set]',
          '[object Date]', '[object RegExp]', '[object URL]', '[object Error]', '[object ArrayBuffer]']);
        if (!supported.has(tag) && !ArrayBuffer.isView(item))
          throw new Error(`Storage export cannot preserve ${tag}; source data was not changed`);
        if (tag === '[object DataView]')
          throw new Error('Storage export cannot preserve DataView; source data was not changed');
      }
      return {fallThrough:item};
    }, {extendedSerialization:true});
    return {encoded};
  }
  async _restoreDB(info) {
    // Upstream restores into a cleared database. Wait for the transaction's
    // commit as well as each request so late disk/quota failures reach the caller.
    const opening = indexedDB.open(info.name, info.version);
    opening.onupgradeneeded = () => {
      for (const store of info.stores) {
        const created = opening.result.createObjectStore(store.name, {autoIncrement:store.autoIncrement, keyPath:store.keyPathArray ?? store.keyPath});
        for (const index of store.indexes)
          created.createIndex(index.name, index.keyPathArray ?? index.keyPath, {unique:index.unique,multiEntry:index.multiEntry});
      }
    };
    const db = await this._idbRequestToPromise(opening);
    try {
      if (db.objectStoreNames.length !== info.stores.length) throw new Error('Database schemas differ; restore into a fresh profile');
      if (!db.objectStoreNames.length) return;
      const inspection = db.transaction(db.objectStoreNames, 'readonly');
      for (const store of info.stores) {
        const existing = inspection.objectStore(store.name);
        if (JSON.stringify(existing.keyPath) !== JSON.stringify(store.keyPathArray ?? store.keyPath ?? null) || existing.autoIncrement !== store.autoIncrement || existing.indexNames.length !== store.indexes.length)
          throw new Error('Database schemas differ; restore into a fresh profile');
        for (const index of store.indexes) {
          const actual = existing.index(index.name);
          if (JSON.stringify(actual.keyPath) !== JSON.stringify(index.keyPathArray ?? index.keyPath) || actual.unique !== index.unique || actual.multiEntry !== index.multiEntry)
            throw new Error('Database indexes differ; restore into a fresh profile');
        }
      }
      const tx = db.transaction(db.objectStoreNames, 'readwrite');
      const committed = new Promise((resolve,reject) => {
        tx.oncomplete=resolve;
        tx.onabort=()=>reject(tx.error || new Error('IndexedDB restore aborted'));
        tx.onerror=()=>reject(tx.error || new Error('IndexedDB restore failed'));
      });
      for (const store of info.stores) {
        const target = tx.objectStore(store.name);
        target.clear();
        for (const record of store.records)
          target.add('value' in record ? record.value : parseEvaluationResultValue(record.valueEncoded),
            'key' in record ? record.key : parseEvaluationResultValue(record.keyEncoded));
      }
      await committed;
    } finally { db.close(); }
  }
  async restore(state, clearExisting) {
    if (!state || typeof state !== 'object') throw new Error('Invalid storage snapshot');
    // Decode and validate before deleting destination data.
    for (const item of state.localStorage ?? [])
      if (typeof item.name !== 'string' || typeof item.value !== 'string') throw new Error('Invalid localStorage entry');
    for (const db of state.indexedDB ?? []) {
      if (typeof db.name !== 'string' || !Number.isSafeInteger(db.version) || db.version < 1 || !Array.isArray(db.stores))
        throw new Error('Invalid IndexedDB schema');
      for (const store of db.stores) {
        if (typeof store.name !== 'string' || !Array.isArray(store.records) || !Array.isArray(store.indexes)) throw new Error('Invalid object store');
        for (const record of store.records) {
          if (!('value' in record) && !('valueEncoded' in record)) throw new Error('Missing IndexedDB value');
          if ('valueEncoded' in record) parseEvaluationResultValue(record.valueEncoded);
          if ('keyEncoded' in record) {
            const key = parseEvaluationResultValue(record.keyEncoded); indexedDB.cmp(key,key);
          }
        }
      }
    }
    const existing = new Map((await indexedDB.databases()).map(db=>[db.name,db.version]));
    for (const db of state.indexedDB ?? []) {
      if (existing.has(db.name) && existing.get(db.name) !== db.version)
        throw new Error('Database versions differ; restore into a fresh profile');
    }
    for (const db of state.indexedDB ?? []) await this._restoreDB(db);
    if (state.localStorage !== undefined) {
      if (clearExisting) localStorage.clear();
      for (const item of state.localStorage) localStorage.setItem(item.name,item.value);
    }
    if (state.opfs !== undefined) await this._restoreOPFS(state);
    // Service workers, CacheStorage and sessionStorage are not in this snapshot.
    // Preserve them rather than clearing data we cannot restore.
  }

}

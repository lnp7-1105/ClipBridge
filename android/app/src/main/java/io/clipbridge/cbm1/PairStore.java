package io.clipbridge.cbm1;

import android.content.Context;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;
import android.util.AtomicFile;
import java.io.File;
import java.io.FileNotFoundException;
import java.io.FileOutputStream;
import java.nio.charset.StandardCharsets;
import java.security.KeyStore;
import java.util.Arrays;
import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;

final class PairStore {
    private static final String ALIAS = "io.clipbridge.cbm1.pair.v1";
    private static final byte[] AAD = Wire.ascii(ALIAS);
    private final AtomicFile file;

    PairStore(Context context) {
        file = new AtomicFile(new File(context.getNoBackupFilesDir(), "pair.v1"));
    }

    synchronized Wire.Pairing load() throws Problem {
        byte[] plain = null;
        try {
            byte[] blob = file.readFully();
            Problem.require(blob.length > 29 && blob.length <= 800 && blob[0] == 1);
            SecretKey key = (SecretKey) store().getKey(ALIAS, null);
            Problem.require(key != null);
            Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
            cipher.init(Cipher.DECRYPT_MODE, key, new GCMParameterSpec(128, Arrays.copyOfRange(blob, 1, 13)));
            cipher.updateAAD(AAD);
            plain = cipher.doFinal(blob, 13, blob.length - 13);
            String[] fields = Wire.utf8(plain).split("\n", -1);
            Problem.require(fields.length == 2);
            return Wire.Pairing.parse(Relay.origin(fields[0]), fields[1], false);
        } catch (FileNotFoundException e) {
            if (!file.getBaseFile().exists()) return null;
            throw new Problem("无法读取本机配对。");
        } catch (Exception e) {
            throw new Problem("无法验证或解锁本机配对。请在电脑上核对新增槽。");
        } finally {
            if (plain != null) Arrays.fill(plain, (byte) 0);
        }
    }

    synchronized void save(Wire.Pairing pair, Relay.Guard guard) throws Problem {
        byte[] plain = null;
        FileOutputStream output = null;
        boolean attempted = false;
        try {
            Wire.Pairing existing = load();
            if (existing != null) {
                existing.clear();
                throw new Problem("本机已有配对。");
            }
            guard.check();
            KeyStore store = store();
            SecretKey key = (SecretKey) store.getKey(ALIAS, null);
            if (key == null) {
                KeyGenerator generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore");
                generator.init(new KeyGenParameterSpec.Builder(ALIAS,
                        KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
                        .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                        .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                        .setRandomizedEncryptionRequired(true)
                        .setKeySize(256)
                        .build());
                key = generator.generateKey();
            }
            Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
            cipher.init(Cipher.ENCRYPT_MODE, key);
            cipher.updateAAD(AAD);
            byte[] iv = cipher.getIV();
            Problem.require(iv != null && iv.length == 12);
            plain = (pair.origin.toASCIIString() + "\n" + pair.localRecord()).getBytes(StandardCharsets.UTF_8);
            byte[] blob = Wire.join(Wire.join(new byte[]{1}, iv), cipher.doFinal(plain));
            guard.check();
            output = file.startWrite();
            attempted = true;
            output.write(blob);
            guard.check();
            file.finishWrite(output);
            output = null;
            Wire.Pairing checked = load();
            try {
                Problem.require(checked != null && checked.origin.equals(pair.origin)
                        && checked.localRecord().equals(pair.localRecord()));
            } finally {
                if (checked != null) checked.clear();
            }
        } catch (Exception e) {
            if (output != null) file.failWrite(output);
            if (attempted) {
                try {
                    forget();
                } catch (Problem ignored) {
                    throw new Problem("本机保存失败，无法确认本机记录已清除。");
                }
            }
            throw new Problem("无法保存或复核本机配对。");
        } finally {
            if (plain != null) Arrays.fill(plain, (byte) 0);
        }
    }

    synchronized void forget() throws Problem {
        try {
            KeyStore store = store();
            store.deleteEntry(ALIAS);
            Problem.require(!store.containsAlias(ALIAS));
            file.delete();
            Problem.require(!file.getBaseFile().exists());
        } catch (Exception e) {
            throw new Problem("无法确认本机配对已清除。");
        }
    }

    private static KeyStore store() throws Exception {
        KeyStore store = KeyStore.getInstance("AndroidKeyStore");
        store.load(null);
        return store;
    }
}

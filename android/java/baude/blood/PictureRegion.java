package baude.blood;

import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.BitmapRegionDecoder;
import android.graphics.ColorSpace;
import android.graphics.Matrix;
import android.graphics.Rect;
import android.graphics.RectF;
import android.media.ExifInterface;
import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;

final class PictureRegion {
    private static Matrix orientation(int tag) {
        Matrix m = new Matrix();
        switch (tag) {
            case 2: m.setScale(-1, 1); break;
            case 3: m.setRotate(180); break;
            case 4: m.setScale(1, -1); break;
            case 5: m.setRotate(90); m.postScale(-1, 1); break;
            case 6: m.setRotate(90); break;
            case 7: m.setRotate(270); m.postScale(-1, 1); break;
            case 8: m.setRotate(270); break;
        }
        return m;
    }

    static byte[] decode(byte[] data) throws IOException {
        ByteBuffer request = ByteBuffer.wrap(data).order(ByteOrder.LITTLE_ENDIAN);
        long stamp = request.getLong();
        int slot = request.getInt(), x = request.getInt(), y = request.getInt();
        int w = request.getInt(), h = request.getInt(), screenW = request.getInt(), screenH = request.getInt();
        int at = request.position(), length = data.length - at;
        int tag = 1;
        if ((data[at] & 255) == 255 && (data[at+1] & 255) == 216) {
            ExifInterface exif = new ExifInterface(new ByteArrayInputStream(data, at, length));
            tag = exif.getAttributeInt(ExifInterface.TAG_ORIENTATION, 1);
        } else if ((data[at] & 255) != 137 && data[at] != 'R') return null;
        BitmapRegionDecoder decoder = BitmapRegionDecoder.newInstance(data, at, length, false);
        if (decoder == null) return null;
        Bitmap pixels = null;
        try {
            // Viewer coordinates include EXIF orientation. RegionDecoder uses file coordinates.
            Matrix turn = orientation(tag), inverse = new Matrix();
            RectF bounds = new RectF(0, 0, decoder.getWidth(), decoder.getHeight());
            turn.mapRect(bounds);
            turn.postTranslate(-bounds.left, -bounds.top);
            if (!turn.invert(inverse)) return null;
            RectF area = new RectF(x, y, x + w, y + h);
            inverse.mapRect(area);
            Rect src = new Rect();
            area.round(src);
            if (src.left < 0 || src.top < 0 || src.right > decoder.getWidth() || src.bottom > decoder.getHeight()) return null;

            double scale = Math.min(1, Math.min(Math.sqrt(2320000.0 / ((long)w*h)),
                    Math.min((screenW + 2.0) / w, (screenH + 2.0) / h)));
            BitmapFactory.Options opt = new BitmapFactory.Options();
            opt.inPreferredConfig = Bitmap.Config.ARGB_8888;
            opt.inPreferredColorSpace = ColorSpace.get(ColorSpace.Named.SRGB);
            opt.inSampleSize = 1;
            while (opt.inSampleSize * 2 * scale <= 1) opt.inSampleSize *= 2;
            pixels = decoder.decodeRegion(src, opt);
            if (pixels == null) return null;
            if (tag != 1) {
                Bitmap rotated = Bitmap.createBitmap(pixels, 0, 0, pixels.getWidth(), pixels.getHeight(), orientation(tag), false);
                if (rotated != pixels) pixels.recycle();
                pixels = rotated;
            }
            int width = Math.max(1, (int)Math.round(w * scale)), height = Math.max(1, (int)Math.round(h * scale));
            if (pixels.getWidth() != width || pixels.getHeight() != height) {
                Bitmap smaller = Bitmap.createScaledBitmap(pixels, width, height, true);
                pixels.recycle();
                pixels = smaller;
            }
            byte[] answer = Wire.rgba(pixels, width, height, 20);
            ByteBuffer.wrap(answer).order(ByteOrder.LITTLE_ENDIAN).putLong(stamp).putInt(slot).putInt(width).putInt(height);
            return answer;
        } finally {
            if (pixels != null) pixels.recycle();
            decoder.recycle();
        }
    }
}

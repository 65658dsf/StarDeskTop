import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

struct WeatherReading: Equatable {
    let name: String
    let temp: String
    let text: String

    struct Place: Decodable { let latitude, longitude: Double; let name: String }
    private struct Geocoding: Decodable {
        let results: [Place]?
    }
    private struct Report: Decodable {
        struct Current: Decodable {
            let temperature_2m: Double
            let relative_humidity_2m: Int
            let weather_code: Int
        }
        let current: Current
    }
    static func describe(_ code: Int) -> String {
        switch code {
        case 0: return "晴"
        case 1: return "晴间多云"
        case 2: return "多云"
        case 3: return "阴"
        case 45, 48: return "雾"
        case 51...57: return "毛毛雨"
        case 61...65: return "雨"
        case 66, 67: return "冻雨"
        case 71...77: return "雪"
        case 80...82: return "阵雨"
        case 85, 86: return "阵雪"
        case 95...99: return "雷雨"
        default: return "天气"
        }
    }
    private static func request(_ url: URL) async throws -> Data {
        let (data, response) = try await URLSession.shared.data(for: URLRequest(url: url, timeoutInterval: 10))
        guard let http = response as? HTTPURLResponse, http.statusCode == 200,
              data.count <= 1_048_576 else { throw URLError(.badServerResponse) }
        return data
    }
    static func read(_ data: Data, place: String) throws -> WeatherReading {
        let weather = try JSONDecoder().decode(Report.self, from: data).current
        return WeatherReading(name: place, temp: String(format: "%.0f°C", weather.temperature_2m),
            text: "\(describe(weather.weather_code))  ·  湿度 \(weather.relative_humidity_2m)%")
    }
    private static func geocode(_ city: String) async throws -> Place {
        var query = URLComponents(string: "https://geocoding-api.open-meteo.com/v1/search")!
        query.queryItems = [URLQueryItem(name: "name", value: city), URLQueryItem(name: "language", value: "zh"),
                            URLQueryItem(name: "count", value: "1")]
        guard let url = query.url else { throw URLError(.badURL) }
        let data = try await request(url)
        let locations = try JSONDecoder().decode(Geocoding.self, from: data)
        guard let place = locations.results?.first else { throw URLError(.resourceUnavailable) }
        return place
    }
    static func fetch(_ city: String, cached: Place?) async throws -> (Place, WeatherReading) {
        let place: Place
        if let cached { place = cached } else { place = try await geocode(city) }
        try Task.checkCancellation()
        let params = "latitude=\(place.latitude)&longitude=\(place.longitude)&current=temperature_2m,weather_code,relative_humidity_2m&forecast_days=1"
        guard let api = URL(string: "https://api.open-meteo.com/v1/forecast?" + params) else { throw URLError(.badURL) }
        let forecast = try await request(api)
        return (place, try read(forecast, place: place.name))
    }
}
